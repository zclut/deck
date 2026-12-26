use deck::{agents, app, automation, client, config, daemon, files, git, hooks, i18n, input, model, mouse, protocol, scm, side, state, term, trash, ui, usage, vimrc, trf};
use deck::base64;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyboardEnhancementFlags, MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::layout::Rect;

use app::{App, Effect, Hits, MouseAct, QuitKind, Target};
use input::ScrollCmd;
use config::Config;
use client::Client;
use protocol::{Event as DEvent, Request, SpawnSpec};
use term::Terminals;
use i18n::tr;

const TICK: Duration = Duration::from_millis(100);

enum AppEvent {
    Term(Event),
    Daemon(DEvent),
    DaemonGone,
    /// A git command run in the background finished.
    Git(GitDone),
    /// Fresh plan usage of the agents.
    Usage(Vec<usage::Usage>),
    /// Files pasted into the files panel were copied (their new names).
    FilesCopied(Result<Vec<String>, String>),
    /// Next frame of the video being played (`video` tells which one).
    VideoFrame { video: u64, png: PathBuf },
    /// A page of commit history (`skip` commits in).
    HistoryPage { root: PathBuf, skip: usize, result: Result<serde_json::Value, String> },
    /// The files of one commit.
    CommitFiles { root: PathBuf, hash: String, result: Result<serde_json::Value, String> },
    /// The models an agent program can use (for the bot form).
    Models { agent: String, result: Result<Vec<(String, String)>, String> },
}

/// Longest wait for a model to write a commit message.
const GENERATE_TIMEOUT: Duration = Duration::from_secs(120);

enum GitDone {
    Status { root: PathBuf, result: Result<side::GitStatus, String> },
    Created { repo: PathBuf, result: Result<model::Workspace, String> },
    Removed { path: PathBuf, result: Result<Option<String>, String> },
    Generated { id: u64, result: Result<String, String> },
    Committed { result: Result<String, String> },
    Op { result: Result<String, String> },
}

/// Add worktrees made outside deck and refresh branch names.
fn sync_worktrees(folders: &mut [model::Folder]) {
    for f in folders {
        if let Ok(list) = git::worktrees(&f.repo_path) {
            state::sync_folder(f, &list);
        }
    }
}

fn main() -> Result<()> {
    // Before any output: every message follows the configured language.
    i18n::set(config::language(&config::config_dir()));
    let socket = protocol::socket_path()?;
    match std::env::args().nth(1).as_deref() {
        None => tui(&socket),
        Some("daemon") => daemon::run(&socket),
        Some("keys") => keys_debug(),
        Some("usage") => {
            print_usage();
            Ok(())
        }
        Some("hook") => {
            hooks::run(&std::env::args().skip(2).collect::<Vec<_>>());
            Ok(())
        }
        Some("kill-server") => {
            if client::kill_server(&socket)? {
                println!("{}", tr("daemon stopped", "daemon detenido"));
            } else {
                println!("{}", tr("no daemon running", "no hay daemon corriendo"));
            }
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("deck {} ({} {})", env!("CARGO_PKG_VERSION"), tr("protocol", "protocolo"), protocol::PROTOCOL);
            Ok(())
        }
        Some(other) => {
            eprintln!(
                "{}",
                trf!(
                    "usage: deck [daemon | kill-server | usage | --version]\nunknown argument: {other}",
                    "uso: deck [daemon | kill-server | usage | --version]\nargumento desconocido: {other}"
                )
            );
            std::process::exit(2);
        }
    }
}

fn connect(socket: &Path, tx: &Sender<AppEvent>) -> Result<Client> {
    let mut c = Client::connect_or_start(socket, tx.clone(), AppEvent::Daemon, AppEvent::DaemonGone)?;
    c.send(&Request::List)?;
    if c.has_agents() {
        c.send(&Request::Agents)?;
    }
    Ok(c)
}

fn tui(socket: &Path) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    // Connect before taking over the screen so errors print normally.
    let client = connect(socket, &tx)?;

    // Ask whether the terminal speaks the kitty keyboard protocol (Ghostty
    // does): with it, Cmd+P reaches deck. Done before the input thread
    // starts reading, which would swallow the answer.
    let kitty = std::env::var_os("DECK_LEGACY_KEYS").is_none()
        && matches!(ratatui::crossterm::terminal::supports_keyboard_enhancement(), Ok(true));

    let input_tx = tx.clone();
    thread::spawn(move || {
        while let Ok(ev) = event::read() {
            if input_tx.send(AppEvent::Term(ev)).is_err() {
                return;
            }
        }
    });

    let ui = Ui::new(client, socket, tx)?;
    let mouse = ui.config.mouse;
    let mut terminal = ratatui::init();
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    if mouse {
        let _ = execute!(std::io::stdout(), EnableMouseCapture);
    }
    if kitty {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        let _ = execute!(std::io::stdout(), PushKeyboardEnhancementFlags(flags));
    }
    let result = ui.run(&mut terminal, &rx);
    if kitty {
        let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(std::io::stdout(), DisableBracketedPaste, DisableMouseCapture);
    ratatui::restore();
    let quit = result?;
    if quit == QuitKind::Detach {
        println!(
            "{}",
            tr(
                "deck: detached. Processes keep running; `deck` to come back, `deck kill-server` to stop them.",
                "deck: desacoplado. Los procesos siguen vivos; `deck` para volver, `deck kill-server` para pararlos."
            )
        );
    }
    Ok(())
}

struct Ui {
    app: App,
    client: Client,
    terms: Terminals,
    socket: PathBuf,
    /// `--settings` file for claude tabs (None if it could not be written).
    claude_settings: Option<PathBuf>,
    /// This binary, for hooks.
    deck: PathBuf,
    tx: Sender<AppEvent>,
    /// Sessions the daemon had at connect time; `None` until it answers.
    daemon_sessions: Option<HashSet<String>>,
    /// Tabs we already asked the daemon to spawn or attach.
    requested: HashSet<String>,
    config_dir: PathBuf,
    config: Config,
    /// Last state written to disk, to skip identical writes.
    saved: String,
    /// Image preview on screen: the file and where it is.
    shown_image: Option<(PathBuf, Rect)>,
    /// Video or GIF being played in the preview, which one, and where
    /// (area, one cell in pixels).
    player: Option<files::Player>,
    video_gen: u64,
    video_at: Option<(Rect, (f64, f64))>,
    /// Offer to relaunch restored tabs once the daemon answers.
    offer_relaunch: bool,
    /// Terminal size of the last frame, for tabs started in the background.
    last_size: (u16, u16),
    /// Ask the git worker for the status of a folder.
    status_tx: Sender<PathBuf>,
    last_git: Instant,
    /// Clickable areas of the last frame.
    hits: Hits,
    /// Time and cell of the last left click, for double clicks.
    last_click: Option<(Instant, u16, u16)>,
    /// Held while this deck runs the scheduled tasks (one instance does).
    sched_lock: Option<automation::SchedulerLock>,
    last_sched: Option<Instant>,
}

/// How often due scheduled tasks are looked for.
const SCHED_EVERY: Duration = Duration::from_secs(30);

/// Two clicks on one cell within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Runs `git status` off the UI thread; only the latest request counts.
/// macOS: pbcopy. Elsewhere: OSC 52, which the terminal turns into a copy.
fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write as _;
    if cfg!(target_os = "macos")
        && let Ok(mut child) = std::process::Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        return child.wait().is_ok_and(|s| s.success());
    }
    let mut out = std::io::stdout();
    write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes())).and_then(|_| out.flush()).is_ok()
}

/// How often plan usage is read again.
const USAGE_EVERY: Duration = Duration::from_secs(5 * 60);

/// Reads plan usage now and every few minutes, until deck exits.
fn usage_worker(tx: Sender<AppEvent>, home: PathBuf) {
    thread::spawn(move || {
        loop {
            let list = usage::fetch_all(&home);
            if list.is_empty() || tx.send(AppEvent::Usage(list)).is_err() {
                return; // nobody signed in, or deck closed
            }
            thread::sleep(USAGE_EVERY);
        }
    });
}

/// `deck usage`: what the header shows, as text.
fn print_usage() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let list = usage::fetch_all(&home);
    if list.is_empty() {
        println!("{}", tr("not signed in to claude or codex", "sin sesión en claude ni codex"));
    }
    let now = usage::now();
    for u in list {
        let name = match u.provider {
            usage::Provider::Claude => "claude",
            usage::Provider::Codex => "codex",
        };
        if let Some(e) = u.error {
            println!("{name:7} {e}");
            continue;
        }
        let windows: Vec<String> = u
            .windows
            .iter()
            .map(|w| {
                let reset = w.resets_at.map(|t| format!(" ({} {})", tr("resets in", "se reinicia en"), usage::until(t, now)));
                format!("{:>3} {:>3.0}%{}", w.label, w.used, reset.unwrap_or_default())
            })
            .collect();
        println!("{name:7} {}", windows.join("   "));
    }
}

fn git_worker(tx: Sender<AppEvent>) -> Sender<PathBuf> {
    let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
    thread::spawn(move || {
        while let Ok(mut root) = req_rx.recv() {
            while let Ok(newer) = req_rx.try_recv() {
                root = newer;
            }
            let result = git::status(&root).map_err(|e| format!("{e:#}"));
            if tx.send(AppEvent::Git(GitDone::Status { root, result })).is_err() {
                return;
            }
        }
    });
    req_tx
}

/// How often the right panel re-reads git.
const GIT_EVERY: Duration = Duration::from_secs(2);

impl Ui {
    fn new(client: Client, socket: &Path, tx: Sender<AppEvent>) -> Result<Self> {
        let dir = config::config_dir();
        let (config, cfg_warning) = config::load(&dir);
        ui::icons::init(config.ascii_icons);
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let here = state::repo_root(&cwd).unwrap_or_else(|| cwd.clone());
        let mut warnings: Vec<String> = cfg_warning.into_iter().collect();
        let (projects, active, restored) = match state::load(&dir) {
            state::Loaded::Ok(p, a) => (p, a, true),
            state::Loaded::Fresh => (state::bootstrap(&cwd)?, 0, false),
            state::Loaded::Broken(msg) => {
                warnings.push(msg);
                (state::bootstrap(&cwd)?, 0, false)
            }
        };
        let mut projects = projects;
        for p in &mut projects {
            sync_worktrees(&mut p.folders);
        }
        let templates = config::templates(&config, config::detected_templates());
        let mut app = App::new(projects, side::SidePanel::default(), templates);
        app.editor = config.editor.clone();
        app.commit_models = config::commit_models(&config, agents::installed);
        app.notify = config.notify;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        app.vimrc = vimrc::for_editor(&config.editor, &dir, home.as_deref()).ok().flatten();
        let deck = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("deck"));
        let claude_settings = hooks::write_claude_settings(&dir, &deck).ok();
        app.auto.dir = Some(dir.clone());
        app.auto.claude_settings = claude_settings.clone();
        app.auto.deck = deck.clone();
        app.auto.base_templates = app.templates.clone();
        app.refresh_templates();
        if !client.has_agents() {
            app.say(tr(
                "the daemon is from an older version: no agent status until `deck kill-server`",
                "el daemon es de una versión anterior: sin estado de agentes hasta `deck kill-server`",
            ));
        }
        let tx_for_git = tx.clone();
        if config.usage
            && let Some(home) = home.clone()
        {
            usage_worker(tx.clone(), home);
        }
        app.keys.prefix = config.prefix;
        app.keys.esc = config.esc;
        app.open_at(active, Some(&here));
        if let Some(w) = warnings.pop() {
            app.say(w);
        }
        Ok(Ui {
            app,
            client,
            terms: Terminals::default(),
            socket: socket.to_path_buf(),
            claude_settings,
            deck,
            tx,
            daemon_sessions: None,
            requested: HashSet::new(),
            config_dir: dir,
            config,
            saved: String::new(),
            shown_image: None,
            player: None,
            video_gen: 0,
            video_at: None,
            offer_relaunch: restored,
            last_size: (24, 80),
            status_tx: git_worker(tx_for_git),
            last_git: Instant::now(),
            hits: Hits::default(),
            last_click: None,
            sched_lock: None,
            last_sched: None,
        })
    }

    fn mouse(&mut self, m: MouseEvent) -> Result<()> {
        if self.forward_mouse(&m)? {
            return Ok(());
        }
        if self.select_with_mouse(&m) {
            return Ok(());
        }
        let Some(target) = self.hits.at(m.column, m.row) else { return Ok(()) };
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let now = Instant::now();
                let double = self.last_click.is_some_and(|(t, x, y)| {
                    now.duration_since(t) <= DOUBLE_CLICK && (x, y) == (m.column, m.row)
                });
                // A third click starts over.
                self.last_click = if double { None } else { Some((now, m.column, m.row)) };
                let act = if double { MouseAct::DoubleClick } else { MouseAct::Click };
                self.app.on_mouse(target, act);
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = m.kind == MouseEventKind::ScrollUp;
                if target == Target::Terminal && self.app.overlay == app::Overlay::None {
                    self.wheel_on_terminal(up)?;
                } else {
                    self.app.on_mouse(target, if up { MouseAct::WheelUp } else { MouseAct::WheelDown });
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Draw or remove the image preview after a frame: only when it
    /// changes, since the terminal keeps it until told otherwise.
    fn sync_image(&mut self) {
        let want = match &self.app.overlay {
            app::Overlay::Image { rel } => self
                .hits
                .rect(Target::ImageArea)
                .map(|r| (state::expand_home(&self.app.active_ws().path).join(rel), r)),
            _ => None,
        };
        if want == self.shown_image {
            return;
        }
        use std::io::Write as _;
        let mut out = std::io::stdout();
        self.player = None;
        self.video_at = None;
        if self.shown_image.take().is_some() {
            let _ = write!(out, "{}", files::KITTY_CLEAR);
            let _ = out.flush();
        }
        let Some((path, area)) = want else { return };
        // One cell in pixels; 1:2 if the terminal doesn't say.
        let cell = match ratatui::crossterm::terminal::window_size() {
            Ok(w) if w.width > 0 && w.columns > 0 => (w.width as f64 / w.columns as f64, w.height as f64 / w.rows as f64),
            _ => (8.0, 16.0),
        };
        let cache = self.config_dir.join("cache");
        let shown = if files::media(&path) == files::Media::Video {
            self.video_gen += 1;
            let (video, tx) = (self.video_gen, self.tx.clone());
            let px = ((area.width as f64 * cell.0) as u32, (area.height as f64 * cell.1) as u32);
            let started = files::play(&path, &cache.join("video"), px, move |png| tx.send(AppEvent::VideoFrame { video, png }).is_ok());
            match started {
                Ok(p) => {
                    self.player = Some(p);
                    self.video_at = Some((area, cell));
                    Ok(())
                }
                // No ffmpeg: a GIF still shows its first frame.
                Err(e) if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")) => files::as_png(&path, &cache)
                    .and_then(|png| files::show_image(&mut out, &png, area, cell))
                    .map_err(|_| e),
                Err(e) => Err(e),
            }
        } else {
            files::as_png(&path, &cache).and_then(|png| files::show_image(&mut out, &png, area, cell))
        };
        if let Err(e) = shown {
            self.app.say(format!("{e:#}"));
        }
        self.shown_image = Some((path, area));
    }

    /// Dragging over a tab selects its text. Returns true if the event was
    /// only that (a press still goes on to focus the tab).
    fn select_with_mouse(&mut self, m: &MouseEvent) -> bool {
        let Some(area) = self.hits.rect(Target::Terminal) else { return false };
        let at = (
            m.row.clamp(area.y, area.bottom().saturating_sub(1)) - area.y,
            m.column.clamp(area.x, area.right().saturating_sub(1)) - area.x,
        );
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let inside = area.contains(ratatui::layout::Position { x: m.column, y: m.row });
                self.app.selection = match self.app.active_tab() {
                    Some(t) if inside && self.app.overlay == app::Overlay::None => {
                        Some(app::Selection { tab: t.id.clone(), anchor: at, head: at })
                    }
                    _ => None,
                };
                false
            }
            MouseEventKind::Drag(MouseButton::Left) => match &mut self.app.selection {
                Some(sel) => {
                    sel.head = at;
                    true
                }
                None => false,
            },
            MouseEventKind::Up(MouseButton::Left) => {
                if self.app.selection.as_ref().is_some_and(app::Selection::is_empty) {
                    self.app.selection = None;
                }
                self.app.selection.is_some()
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.app.selection = None;
                false
            }
            _ => false,
        }
    }

    /// Cmd+C: the selected text to the clipboard.
    fn copy_selection(&mut self) {
        let Some(sel) = self.app.selection.take().filter(|s| !s.is_empty()) else { return };
        let Some(screen) = self.terms.screen(&sel.tab) else { return };
        let ((r0, c0), (r1, c1)) = sel.range();
        // The end column is exclusive.
        let text = screen.contents_between(r0, c0, r1, c1 + 1);
        if text.is_empty() {
            return;
        }
        if copy_to_clipboard(&text) {
            let n = text.chars().count();
            self.app.say(trf!("copied {n} characters", "copiados {n} caracteres"));
        } else {
            self.app.say(tr("could not copy", "no se pudo copiar"));
        }
    }

    /// Send the event to the program in the tab if it asked for the mouse
    /// and we are typing in it. Returns true if it was sent.
    fn forward_mouse(&mut self, m: &MouseEvent) -> Result<bool> {
        if self.app.mode != app::Mode::Terminal || self.app.overlay != app::Overlay::None {
            return Ok(false);
        }
        let Some(area) = self.hits.rect(Target::Terminal) else { return Ok(false) };
        let Some(tab) = self.app.active_tab().filter(|t| t.status == model::TabStatus::Running) else {
            return Ok(false);
        };
        let Some(screen) = self.terms.screen(&tab.id) else { return Ok(false) };
        let mode = screen.mouse_protocol_mode();
        if mode == vt100::MouseProtocolMode::None {
            return Ok(false);
        }
        // Drags may leave the area: clamp them to its edge.
        let inside = area.contains(ratatui::layout::Position { x: m.column, y: m.row });
        if !inside && !matches!(m.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            return Ok(false);
        }
        let col = m.column.clamp(area.x, area.right().saturating_sub(1)) - area.x;
        let row = m.row.clamp(area.y, area.bottom().saturating_sub(1)) - area.y;
        if let Some(data) = mouse::encode(m, col, row, mode, screen.mouse_protocol_encoding()) {
            self.client.send(&Request::Input { id: tab.id.clone(), data })?;
        }
        Ok(true)
    }

    /// Wheel over a program that does not handle the mouse: arrows for
    /// full-screen programs, history otherwise.
    fn wheel_on_terminal(&mut self, up: bool) -> Result<()> {
        const LINES: isize = 3;
        let Some(tab) = self.app.active_tab() else { return Ok(()) };
        let id = tab.id.clone();
        let running = tab.status == model::TabStatus::Running;
        let Some(screen) = self.terms.screen(&id) else { return Ok(()) };
        if screen.alternate_screen() {
            if running {
                let arrow: &[u8] = match (up, screen.application_cursor()) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1b[A",
                    (false, true) => b"\x1bOB",
                    (false, false) => b"\x1b[B",
                };
                self.client.send(&Request::Input { id, data: arrow.repeat(LINES as usize) })?;
            }
            return Ok(());
        }
        if up {
            if screen.scrollback_len() > 0 {
                self.app.apply(input::Action::EnterScroll(ScrollCmd::Lines(LINES)));
            }
        } else if self.app.mode == app::Mode::Scroll {
            self.terms.scroll(&id, -LINES);
            // Back at the bottom: leave history on its own.
            if self.terms.screen(&id).is_some_and(|s| s.scrollback() == 0) {
                self.app.apply(input::Action::ExitScroll { to_terminal: false });
            }
        }
        Ok(())
    }

    /// Point the right panel at the active workspace and keep its git
    /// data fresh while it is visible.
    fn sync_side(&mut self) {
        let root = state::expand_home(&self.app.active_ws().path);
        let changed = self.app.side.root.as_deref() != Some(root.as_path());
        if changed {
            self.app.side.set_root(&root);
        }
        if changed || (self.app.side_shown() && self.last_git.elapsed() >= GIT_EVERY) {
            self.refresh_git();
        }
        if self.app.side_shown() && self.app.side.view == side::SideView::History {
            self.load_history(&root);
        }
    }

    /// Every 30 s, once the daemon answered: run due tasks if this deck
    /// holds the scheduler lock (another deck or the app may).
    fn scheduler(&mut self) {
        if self.daemon_sessions.is_none() || self.last_sched.is_some_and(|t| t.elapsed() < SCHED_EVERY) {
            return;
        }
        self.last_sched = Some(Instant::now());
        if automation::hold_lock(&self.config_dir, &mut self.sched_lock) {
            self.app.run_due(deck::cron::now());
        }
    }

    /// Read the models the bot form asks for, off the UI thread.
    fn read_models(&mut self) {
        for agent in std::mem::take(&mut self.app.auto.models_want) {
            let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { continue };
            let tx = self.tx.clone();
            thread::spawn(move || {
                let result = deck::models::agent_models(&agent, &home);
                let _ = tx.send(AppEvent::Models { agent, result });
            });
        }
    }

    /// Read what the history view asks for, off the UI thread.
    fn load_history(&mut self, root: &Path) {
        if let Some((root, skip)) = self.app.side.history.want(root) {
            let tx = self.tx.clone();
            thread::spawn(move || {
                let result = scm::log(&root, skip, deck::history::PAGE).map_err(|e| format!("{e:#}"));
                let _ = tx.send(AppEvent::HistoryPage { root, skip, result });
            });
        }
        if let Some((root, hash)) = self.app.side.history.want_files() {
            let tx = self.tx.clone();
            thread::spawn(move || {
                let result = scm::commit_files(&root, &hash).map_err(|e| format!("{e:#}"));
                let _ = tx.send(AppEvent::CommitFiles { root, hash, result });
            });
        }
    }

    fn refresh_git(&mut self) {
        if let Some(root) = self.app.side.root.clone() {
            let _ = self.status_tx.send(root);
            self.last_git = Instant::now();
        }
    }

    /// Write `state.toml` when projects or tabs changed.
    fn save_state(&mut self) {
        let Ok(text) = state::to_string(&self.app.projects, self.app.project) else { return };
        if text == self.saved {
            return;
        }
        match state::save(&self.config_dir, &self.app.projects, self.app.project) {
            Ok(()) => self.saved = text,
            Err(e) => {
                // Remember it anyway so a read-only disk does not flash
                // the error on every frame.
                self.saved = text;
                self.app.say(trf!("could not save the state: {e:#}", "no pude guardar el estado: {e:#}"));
            }
        }
    }

    /// Ask the daemon for a tab's process (spawn or attach), once.
    fn ensure_session(&mut self, id: &str, rows: u16, cols: u16) -> Result<()> {
        let Some(known) = &self.daemon_sessions else { return Ok(()) };
        if self.requested.contains(id) {
            return Ok(());
        }
        let req = if known.contains(id) {
            Request::Attach { id: id.to_string() }
        } else {
            let launch = Launcher { socket: &self.socket, claude_settings: self.claude_settings.as_deref(), deck: &self.deck };
            let Some((spec, resumed)) = spawn_spec(&mut self.app, id, &launch) else { return Ok(()) };
            if let Some(t) = self.app.tab_mut(id) {
                t.resumed = resumed;
            }
            Request::Spawn { id: id.to_string(), spec, rows, cols }
        };
        self.client.send(&req)?;
        self.requested.insert(id.to_string());
        Ok(())
    }

    fn run(mut self, terminal: &mut DefaultTerminal, rx: &Receiver<AppEvent>) -> Result<QuitKind> {
        let mut last_tick = Instant::now();
        loop {
            let size = terminal.size()?;
            self.sync(Rect::new(0, 0, size.width, size.height))?;
            self.sync_side();
            let mut hits = Hits::default();
            terminal.draw(|f| hits = ui::draw(f, &self.app, &self.terms))?;
            self.hits = hits;
            self.sync_image();
            self.save_state();
            if let Some(q) = self.app.quit {
                if q == QuitKind::KillAll {
                    let _ = self.client.send(&Request::Shutdown);
                }
                return Ok(q);
            }

            // Wait for one event, then drain the rest so bursts of PTY
            // output cost a single redraw.
            match rx.recv_timeout(TICK.saturating_sub(last_tick.elapsed())) {
                Ok(ev) => self.handle(ev)?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => anyhow::bail!(tr("event channel closed", "canal de eventos cerrado")),
            }
            while let Ok(ev) = rx.try_recv() {
                self.handle(ev)?;
            }
            if last_tick.elapsed() >= TICK {
                self.app.on_tick();
                last_tick = Instant::now();
                self.scheduler();
                self.read_models();
                for effect in std::mem::take(&mut self.app.effects) {
                    self.effect(effect)?;
                }
            }
        }
    }

    fn app_cursor(&self) -> bool {
        self.app
            .active_tab()
            .and_then(|t| self.terms.screen(&t.id))
            .is_some_and(|s| s.application_cursor())
    }

    fn handle(&mut self, ev: AppEvent) -> Result<()> {
        match ev {
            AppEvent::Term(Event::Key(k)) => {
                // Cmd+C: the file selected in the files panel, else the
                // mouse selection, and nothing else.
                if k.code == ratatui::crossterm::event::KeyCode::Char('c') && k.modifiers == ratatui::crossterm::event::KeyModifiers::SUPER {
                    if !self.app.copy_selected_file() {
                        self.copy_selection();
                    }
                    return Ok(());
                }
                self.app.selection = None;
                let ac = self.app_cursor();
                self.app.alt_screen = self
                    .app
                    .active_tab()
                    .and_then(|t| self.terms.screen(&t.id))
                    .is_some_and(|s| s.alternate_screen());
                self.app.on_key(k, ac);
            }
            AppEvent::Term(Event::Paste(text)) => {
                let bracketed = self
                    .app
                    .active_tab()
                    .and_then(|t| self.terms.screen(&t.id))
                    .is_some_and(|s| s.bracketed_paste());
                self.app.on_paste(&text, bracketed);
            }
            AppEvent::Term(Event::Mouse(m)) => self.mouse(m)?,
            AppEvent::Term(_) => {} // resize: picked up by `sync` on the next loop
            AppEvent::Daemon(ev) => self.daemon_event(ev),
            AppEvent::Usage(list) => self.app.usage = list,
            AppEvent::FilesCopied(result) => {
                self.app.files_copied(result);
            }
            AppEvent::VideoFrame { video, png } => {
                if let (true, Some((area, cell))) = (video == self.video_gen && self.player.is_some(), self.video_at) {
                    let _ = files::show_image(&mut std::io::stdout(), &png, area, cell);
                }
            }
            AppEvent::Git(GitDone::Status { root, result }) => self.app.side.set_git(&root, result),
            AppEvent::Models { agent, result } => self.app.models_arrived(&agent, result),
            AppEvent::HistoryPage { root, skip, result } => self.app.side.history.loaded(&root, skip, result),
            AppEvent::CommitFiles { root, hash, result } => self.app.side.history.files_loaded(&root, &hash, result),
            AppEvent::Git(GitDone::Generated { id, result }) => self.app.commit_generated(id, result),
            AppEvent::Git(GitDone::Committed { result }) => self.app.committed(result),
            AppEvent::Git(GitDone::Op { result }) => self.app.git_done(result),
            AppEvent::Git(GitDone::Created { repo, result }) => match result {
                Ok(ws) => self.app.workspace_created(&repo, ws),
                Err(e) => self.app.say(e),
            },
            AppEvent::Git(GitDone::Removed { path, result }) => match result {
                Ok(note) => {
                    self.app.workspace_removed(&path);
                    self.app.say(note.unwrap_or_else(|| tr("workspace deleted", "workspace borrado").into()));
                }
                Err(e) => self.app.say(e),
            },
            AppEvent::DaemonGone => {
                // Daemon died: start a fresh one. Its processes are gone.
                self.terms.clear();
                self.requested.clear();
                self.daemon_sessions = None;
                self.app.on_daemon_reset();
                self.client = connect(&self.socket, &self.tx)?;
                self.app.say(tr(
                    "the daemon restarted; earlier processes were lost",
                    "el daemon se reinició; los procesos anteriores se perdieron",
                ));
            }
        }
        for effect in std::mem::take(&mut self.app.effects) {
            self.effect(effect)?;
        }
        Ok(())
    }

    fn effect(&mut self, effect: Effect) -> Result<()> {
        {
            match effect {
                Effect::Write { id, data } => self.client.send(&Request::Input { id, data })?,
                Effect::Kill { id } => {
                    self.client.send(&Request::Kill { id: id.clone() })?;
                    self.terms.remove(&id);
                    self.requested.remove(&id);
                }
                Effect::Respawn { id } => {
                    self.terms.remove(&id);
                    self.requested.remove(&id);
                    if let Some(s) = self.daemon_sessions.as_mut() {
                        s.remove(&id);
                    }
                }
                Effect::Start { id } => {
                    // Size is fixed by `sync` when the tab is shown.
                    let (rows, cols) = self.last_size;
                    self.ensure_session(&id, rows, cols)?;
                }
                Effect::RefreshGit => self.refresh_git(),
                Effect::Notify { text } => {
                    // OSC 9: Ghostty (and iTerm2) show it as a desktop notification.
                    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                    use std::io::Write as _;
                    let mut out = std::io::stdout();
                    let _ = write!(out, "\x1b]9;{clean}\x07");
                    let _ = out.flush();
                }
                Effect::Reveal { rel } => {
                    let path = state::expand_home(&self.app.active_ws().path).join(rel);
                    if let Err(e) = files::reveal(&path) {
                        self.app.say(format!("{e:#}"));
                    }
                }
                Effect::LoadMarkdown { rel } => {
                    let path = state::expand_home(&self.app.active_ws().path).join(&rel);
                    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", rel.display()));
                    self.app.open_markdown(rel, text);
                }
                Effect::OpenDefault { rel } => {
                    let path = state::expand_home(&self.app.active_ws().path).join(rel);
                    if let Err(e) = files::open_default(&path) {
                        self.app.say(format!("{e:#}"));
                    }
                }
                Effect::CopyPath { rel } => {
                    let path = state::expand_home(&self.app.active_ws().path).join(&rel);
                    if copy_to_clipboard(&path.to_string_lossy()) {
                        self.app.say(trf!(
                            "copied {}: ⌘V in the files panel pastes it",
                            "copiado {}: ⌘V en el panel de archivos lo pega",
                            rel.display()
                        ));
                    }
                }
                Effect::CopyFiles { sources, dest } => {
                    let root = state::expand_home(&self.app.active_ws().path);
                    let dest = root.join(dest);
                    let sources: Vec<PathBuf> = sources.into_iter().filter(|p| p.exists()).collect();
                    if sources.is_empty() {
                        self.app.say(tr("nothing to paste: no such files", "nada que pegar: esos archivos no existen"));
                    } else {
                        self.app.say(tr("pasting…", "pegando…"));
                        let tx = self.tx.clone();
                        thread::spawn(move || {
                            let result = files::copy_into(&sources, &dest).map_err(|e| format!("{e:#}"));
                            let _ = tx.send(AppEvent::FilesCopied(result));
                        });
                    }
                }
                Effect::Trash { rel } => {
                    let root = state::expand_home(&self.app.active_ws().path);
                    let result = trash::inside(&root, &rel)
                        .and_then(|path| trash::move_to(&trash::trash_dir()?, &path));
                    match result {
                        Ok(_) => self.app.say(trf!("{} moved to the Trash", "{} movido a la Papelera", rel.display())),
                        Err(e) => self.app.say(format!("{e:#}")),
                    }
                    self.app.side.rebuild();
                    self.refresh_git();
                }
                Effect::Scroll { id, cmd } => {
                    let page = self.last_size.0.max(2) as isize - 1;
                    let ok = match cmd {
                        ScrollCmd::Lines(0) => self.terms.scroll(&id, 0),
                        ScrollCmd::Lines(n) => self.terms.scroll(&id, n),
                        ScrollCmd::Pages(n) => self.terms.scroll(&id, n * page),
                        ScrollCmd::Halves(n) => self.terms.scroll(&id, n * (page / 2).max(1)),
                        ScrollCmd::Top => self.terms.scroll_to(&id, true),
                        ScrollCmd::Bottom => self.terms.scroll_to(&id, false) || true,
                    };
                    if !ok && self.app.mode == app::Mode::Scroll {
                        let alt = self.terms.screen(&id).is_some_and(|s| s.alternate_screen());
                        self.app.scroll_unavailable(alt);
                    }
                }
                Effect::LoadPalette => {
                    let project = self.app.projects[self.app.project].name.clone();
                    let repo = self.app.projects[self.app.active.project].folders[self.app.active.folder]
                        .repo_path
                        .clone();
                    let (commands, _) = config::commands_for(&self.config, &project, &repo);
                    let root = state::expand_home(&self.app.active_ws().path);
                    let files = if root.is_dir() { git::list_files(&root) } else { vec![] };
                    self.app.open_palette(files, commands);
                }
                Effect::LoadCommands => {
                    let project = self.app.projects[self.app.project].name.clone();
                    let repo = self.app.projects[self.app.active.project].folders[self.app.active.folder]
                        .repo_path
                        .clone();
                    let (list, warning) = config::commands_for(&self.config, &project, &repo);
                    self.app.open_commands(list);
                    if let Some(w) = warning {
                        self.app.say(w);
                    }
                }
                Effect::SaveCommand { name, run } => match config::append_command(&self.config_dir, &name, &run, &config::Scope::All) {
                    Ok(path) => {
                        self.config = config::load(&self.config_dir).0;
                        self.app.say(trf!("“{name}” saved in {}; c to launch it", "“{name}” guardado en {}; c para lanzarlo", path.display()));
                    }
                    Err(e) => self.app.say(trf!("could not save: {e:#}", "no pude guardar: {e:#}")),
                },
                Effect::NewProject { name, path } => match state::new_folder(Path::new(&path)) {
                    Ok(mut folder) => {
                        sync_worktrees(std::slice::from_mut(&mut folder));
                        self.app.add_project(name, folder)
                    }
                    Err(e) => self.app.say(format!("{e:#}")),
                },
                Effect::AddFolder { path } => match state::new_folder(Path::new(&path)) {
                    Ok(mut folder) => {
                        sync_worktrees(std::slice::from_mut(&mut folder));
                        self.app.add_folder(folder)
                    }
                    Err(e) => self.app.say(format!("{e:#}")),
                },
                Effect::LoadBranches { repo } => {
                    // Not a repo (or no git): the base is typed by hand.
                    let list = git::branches(&state::expand_home(&repo)).unwrap_or_default();
                    self.app.branches_loaded(&repo, list);
                }
                Effect::CreateWorkspace { repo, branch, base } => {
                    let tx = self.tx.clone();
                    thread::spawn(move || {
                        let result = git::add_worktree(&repo, &branch, &base)
                            .map(|path| {
                                state::new_workspace(&path, model::WorkspaceKind::Worktree { branch, base })
                            })
                            .map_err(|e| format!("{e:#}"));
                        let _ = tx.send(AppEvent::Git(GitDone::Created { repo, result }));
                    });
                }
                Effect::CheckWorkspace { repo, path } => {
                    let changes = if path.exists() {
                        git::changes(&path).map_err(|e| format!("{e:#}"))
                    } else {
                        Ok(vec![])
                    };
                    self.app.confirm_delete_ws(repo, path, changes);
                }
                Effect::GenerateCommit { root, all, run, id } => {
                    let tx = self.tx.clone();
                    thread::spawn(move || {
                        let result = git::commit_prompt(&root, all)
                            .and_then(|input| git::run_generator(&root, &run, &input, GENERATE_TIMEOUT))
                            .map_err(|e| format!("{e:#}"));
                        let _ = tx.send(AppEvent::Git(GitDone::Generated { id, result }));
                    });
                }
                Effect::GitOp { root, op } => {
                    let tx = self.tx.clone();
                    thread::spawn(move || {
                        let result = trash::trash_dir()
                            .and_then(|t| scm::run(&root, &t, &op))
                            .map_err(|e| format!("{e:#}"));
                        let _ = tx.send(AppEvent::Git(GitDone::Op { result }));
                    });
                }
                Effect::Commit { root, message, all } => {
                    let tx = self.tx.clone();
                    thread::spawn(move || {
                        let result = git::commit(&root, &message, all).map_err(|e| format!("{e:#}"));
                        let _ = tx.send(AppEvent::Git(GitDone::Committed { result }));
                    });
                }
                Effect::RemoveWorkspace { repo, path, branch } => {
                    let tx = self.tx.clone();
                    thread::spawn(move || {
                        let result = git::remove_worktree(&repo, &path).map_err(|e| format!("{e:#}")).map(|()| {
                            branch.map(|b| match git::delete_branch(&repo, &b) {
                                Ok(()) => trf!("workspace and branch {b} deleted", "workspace y rama {b} borrados"),
                                Err(e) => trf!("workspace deleted; branch {b} stays: {e:#}", "workspace borrado; la rama {b} se queda: {e:#}"),
                            })
                        });
                        let _ = tx.send(AppEvent::Git(GitDone::Removed { path, result }));
                    });
                }
            }
        }
        Ok(())
    }

    fn daemon_event(&mut self, ev: DEvent) {
        match ev {
            DEvent::Hello { .. } => {}
            DEvent::Sessions(list) => {
                self.app.on_sessions(&list);
                self.daemon_sessions = Some(list.into_iter().map(|s| s.id).collect());
                if std::mem::take(&mut self.offer_relaunch) {
                    self.app.offer_relaunch();
                }
            }
            DEvent::Snapshot { id, rows, cols, data } => {
                self.terms.snapshot(id.clone(), rows, cols, &data);
                self.app.on_attached(&id);
            }
            DEvent::Output { id, data } => {
                self.terms.output(&id, &data);
                self.app.on_output(&id);
            }
            DEvent::Exited { id, code } => self.app.on_exited(&id, code),
            DEvent::Error { msg } => self.app.say(msg),
            DEvent::Agent { id, state, session } => self.app.on_agent(&id, state, session, false),
            DEvent::Agents(list) => {
                for (id, state, session) in list {
                    self.app.on_agent(&id, state, session, true);
                }
            }
        }
    }

    /// Make sure the visible tab has a process and the right size.
    fn sync(&mut self, full: Rect) -> Result<()> {
        let (rows, cols) = ui::terminal_size(&self.app, full);
        if rows == 0 || cols == 0 {
            return Ok(());
        }
        self.last_size = (rows, cols);
        let Some(tab) = self.app.active_tab() else { return Ok(()) };
        let id = tab.id.clone();
        self.ensure_session(&id, rows, cols)?;
        if !self.requested.contains(&id) {
            return Ok(());
        }
        if self.terms.resize(&id, rows, cols) {
            self.client.send(&Request::Resize { id, rows, cols })?;
        }
        Ok(())
    }
}

/// Process for a tab, started in its workspace (or here, if the workspace
/// path does not exist).
/// What every spawn needs to know besides the tab.
struct Launcher<'a> {
    socket: &'a Path,
    claude_settings: Option<&'a Path>,
    deck: &'a Path,
}

fn spawn_spec(app: &mut App, id: &str, l: &Launcher) -> Option<(SpawnSpec, bool)> {
    // A bot's first start carries its prompt; the tab keeps it without.
    let first = app.auto.first_launch.remove(id);
    let (ws, tab) = app.find_tab(id)?;
    let tab = match first {
        Some(launch) => model::Tab { launch, ..tab.clone() },
        None => tab.clone(),
    };
    Some(hooks::spawn_spec(ws, &tab, l.socket, l.claude_settings, l.deck))
}

/// `deck keys`: show the raw bytes the terminal sends for each key, with the
/// same keyboard protocol deck uses. Ctrl+C ends.
fn keys_debug() -> Result<()> {
    use std::io::{Read, Write};
    let kitty = std::env::var_os("DECK_LEGACY_KEYS").is_none();
    ratatui::crossterm::terminal::enable_raw_mode()?;
    if kitty {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        let _ = execute!(std::io::stdout(), PushKeyboardEnhancementFlags(flags));
    }
    let mut out = std::io::stdout();
    let _ = write!(out, "{}\r\n", tr("press keys (Ctrl+C to quit)", "pulsa teclas (Ctrl+C para salir)"));
    let _ = out.flush();
    let mut buf = [0u8; 64];
    loop {
        let n = std::io::stdin().read(&mut buf)?;
        if n == 0 || buf[..n] == [3] {
            break;
        }
        let shown: String = buf[..n].iter().map(|b| match b {
            0x1b => "ESC".to_string(),
            0x20..=0x7e => (*b as char).to_string(),
            _ => format!("<{b:02x}>"),
        }).collect();
        let text = String::from_utf8_lossy(&buf[..n]);
        let _ = write!(out, "{shown:<30} {text:?}\r\n");
        let _ = out.flush();
    }
    if kitty {
        let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    ratatui::crossterm::terminal::disable_raw_mode()?;
    Ok(())
}
