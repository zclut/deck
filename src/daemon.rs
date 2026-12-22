//! `deck daemon`: owns every PTY so processes outlive the TUI. One actor
//! thread holds all state; socket readers/writers and PTY readers are threads
//! that talk to it through a channel.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::protocol::{AgentState, Event, PROTOCOL, Request, SessionInfo, SpawnSpec, TabId, read_frame, write_frame};

const SCROLLBACK: usize = 5000;

type ClientId = u64;

enum Msg {
    NewClient(ClientId, Sender<Event>),
    Req(ClientId, Request),
    ClientGone(ClientId),
    Data(TabId, Vec<u8>),
    Exit(TabId, i32),
}

struct Session {
    parser: vt100::Parser,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    exited: Option<i32>,
    subscribers: HashSet<ClientId>,
}

/// Bind the socket and serve until the daemon decides to stop.
pub fn run(socket: &Path) -> Result<()> {
    if socket.exists() {
        // A live daemon answers; a stale file from a crash does not.
        if UnixStream::connect(socket).is_ok() {
            anyhow::bail!(trf!("a daemon is already listening on {}", "ya hay un daemon escuchando en {}", socket.display()));
        }
        std::fs::remove_file(socket)?;
    }
    let listener = UnixListener::bind(socket).with_context(|| format!("bind {}", socket.display()))?;
    eprintln!("{}", trf!("deck daemon {} listening on {}", "deck daemon {} escuchando en {}", std::process::id(), socket.display()));
    let result = serve(listener);
    let _ = std::fs::remove_file(socket);
    eprintln!("deck daemon terminado");
    result
}

/// Serve on an already bound listener. Returns when every client is gone and
/// no process is running, or on `Shutdown`.
pub fn serve(listener: UnixListener) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let accept_tx = tx.clone();
    thread::spawn(move || accept_loop(listener, accept_tx));
    Daemon { tx, sessions: HashMap::new(), clients: HashMap::new(), agents: HashMap::new() }.run(rx);
    Ok(())
}

fn accept_loop(listener: UnixListener, tx: Sender<Msg>) {
    let mut next: ClientId = 0;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        next += 1;
        let cid = next;
        let Ok(mut write_half) = stream.try_clone() else { continue };
        let (ev_tx, ev_rx) = mpsc::channel::<Event>();
        if tx.send(Msg::NewClient(cid, ev_tx)).is_err() {
            return;
        }
        thread::spawn(move || {
            for ev in ev_rx {
                if write_frame(&mut write_half, &ev).is_err() {
                    break;
                }
            }
            let _ = write_half.shutdown(std::net::Shutdown::Both);
        });
        let req_tx = tx.clone();
        thread::spawn(move || {
            let mut read_half = stream;
            while let Ok(Some(req)) = read_frame::<_, Request>(&mut read_half) {
                if req_tx.send(Msg::Req(cid, req)).is_err() {
                    return;
                }
            }
            let _ = req_tx.send(Msg::ClientGone(cid));
        });
    }
}

struct Daemon {
    tx: Sender<Msg>,
    sessions: HashMap<TabId, Session>,
    clients: HashMap<ClientId, Sender<Event>>,
    /// Last state and session reported by each tab's agent.
    agents: HashMap<TabId, (AgentState, Option<String>)>,
}

enum Flow {
    Continue,
    Stop,
}

impl Daemon {
    fn run(mut self, rx: Receiver<Msg>) {
        for msg in rx {
            let flow = match msg {
                Msg::NewClient(cid, tx) => {
                    self.clients.insert(cid, tx);
                    Flow::Continue
                }
                Msg::Req(cid, req) => self.request(cid, req),
                Msg::ClientGone(cid) => {
                    self.clients.remove(&cid);
                    for s in self.sessions.values_mut() {
                        s.subscribers.remove(&cid);
                    }
                    self.idle_check()
                }
                Msg::Data(id, data) => {
                    if let Some(s) = self.sessions.get_mut(&id) {
                        s.parser.process(&data);
                        let subs: Vec<_> = s.subscribers.iter().copied().collect();
                        for cid in subs {
                            self.send(cid, Event::Output { id: id.clone(), data: data.clone() });
                        }
                    }
                    Flow::Continue
                }
                Msg::Exit(id, code) => {
                    if let Some(s) = self.sessions.get_mut(&id) {
                        s.exited = Some(code);
                        let subs: Vec<_> = s.subscribers.iter().copied().collect();
                        for cid in subs {
                            self.send(cid, Event::Exited { id: id.clone(), code });
                        }
                    }
                    self.idle_check()
                }
            };
            if let Flow::Stop = flow {
                break;
            }
        }
        for s in self.sessions.values_mut() {
            if s.exited.is_none() {
                let _ = s.killer.kill();
            }
        }
    }

    fn send(&self, cid: ClientId, ev: Event) {
        if let Some(tx) = self.clients.get(&cid) {
            let _ = tx.send(ev);
        }
    }

    /// Stop when nobody is connected and nothing is running.
    fn idle_check(&self) -> Flow {
        let running = self.sessions.values().any(|s| s.exited.is_none());
        if self.clients.is_empty() && !running { Flow::Stop } else { Flow::Continue }
    }

    fn request(&mut self, cid: ClientId, req: Request) -> Flow {
        match req {
            Request::Hello { .. } => self.send(cid, Event::Hello { protocol: PROTOCOL }),
            Request::List => {
                let mut list: Vec<_> = self
                    .sessions
                    .iter()
                    .map(|(id, s)| SessionInfo { id: id.clone(), exited: s.exited })
                    .collect();
                list.sort_by(|a, b| a.id.cmp(&b.id));
                self.send(cid, Event::Sessions(list));
            }
            Request::Spawn { id, spec, rows, cols } => {
                let alive = self.sessions.get(&id).is_some_and(|s| s.exited.is_none());
                if !alive {
                    self.sessions.remove(&id);
                    match self.spawn(&id, &spec, rows, cols) {
                        Ok(s) => {
                            self.sessions.insert(id.clone(), s);
                        }
                        Err(e) => {
                            self.send(cid, Event::Error { msg: trf!("could not launch {}: {e:#}", "no se pudo lanzar {}: {e:#}", spec.command) });
                            return Flow::Continue;
                        }
                    }
                }
                self.attach(cid, &id);
            }
            Request::Attach { id } => self.attach(cid, &id),
            Request::Input { id, data } => {
                if let Some(s) = self.sessions.get_mut(&id)
                    && s.exited.is_none()
                {
                    let _ = s.writer.write_all(&data).and_then(|_| s.writer.flush());
                }
            }
            Request::Resize { id, rows, cols } => {
                if let Some(s) = self.sessions.get_mut(&id) {
                    let (r, c) = (rows.max(1), cols.max(1));
                    let _ = s.master.resize(PtySize { rows: r, cols: c, pixel_width: 0, pixel_height: 0 });
                    s.parser.screen_mut().set_size(nz(r), nz(c));
                }
            }
            Request::Kill { id } => {
                self.agents.remove(&id);
                if let Some(mut s) = self.sessions.remove(&id)
                    && s.exited.is_none()
                {
                    let _ = s.killer.kill();
                }
                return self.idle_check();
            }
            Request::Shutdown => return Flow::Stop,
            Request::Agent { id, state, session } => {
                let entry = self.agents.entry(id.clone()).or_insert((state, None));
                entry.0 = state;
                if session.is_some() {
                    entry.1 = session;
                }
                let ev = Event::Agent { id, state, session: entry.1.clone() };
                for tx in self.clients.values() {
                    let _ = tx.send(ev.clone());
                }
            }
            Request::Agents => {
                let mut list: Vec<_> = self.agents.iter().map(|(id, (s, sess))| (id.clone(), *s, sess.clone())).collect();
                list.sort();
                self.send(cid, Event::Agents(list));
            }
        }
        Flow::Continue
    }

    fn attach(&mut self, cid: ClientId, id: &TabId) {
        let Some(s) = self.sessions.get_mut(id) else {
            self.send(cid, Event::Error { msg: trf!("no session {id}", "no existe la sesión {id}") });
            return;
        };
        s.subscribers.insert(cid);
        let (rows, cols) = s.parser.screen().size();
        let snap = Event::Snapshot { id: id.clone(), rows: rows.get(), cols: cols.get(), data: snapshot(&mut s.parser) };
        let exited = s.exited;
        self.send(cid, snap);
        if let Some(code) = exited {
            self.send(cid, Event::Exited { id: id.clone(), code });
        }
    }

    fn spawn(&self, id: &TabId, spec: &SpawnSpec, rows: u16, cols: u16) -> Result<Session> {
        let (rows, cols) = (rows.max(1), cols.max(1));
        let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
        let mut cmd = CommandBuilder::new(&spec.command);
        cmd.args(&spec.args);
        cmd.cwd(&spec.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("DECK_TAB_ID", id);
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let tx = self.tx.clone();
        let rid = id.clone();
        let (drained_tx, drained) = mpsc::channel::<()>();
        thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(Msg::Data(rid.clone(), buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
            drop(drained_tx);
        });
        let tx = self.tx.clone();
        let wid = id.clone();
        thread::spawn(move || {
            let code = match child.wait() {
                Ok(st) => st.exit_code() as i32,
                Err(_) => -1,
            };
            // Report the exit after the last output, not before it. A
            // background job still holding the terminal keeps it open, so
            // don't wait for that forever.
            let _ = drained.recv_timeout(Duration::from_millis(500));
            let _ = tx.send(Msg::Exit(wid, code));
        });

        Ok(Session {
            parser: vt100::Parser::new(nz(rows), nz(cols), SCROLLBACK),
            master: pair.master,
            writer,
            killer,
            exited: None,
            subscribers: HashSet::new(),
        })
    }
}

fn nz(n: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(n.max(1)).expect("max(1) is non-zero")
}

/// Bytes that rebuild `screen` (contents, modes, cursor) in a fresh parser.
/// Bytes that rebuild the screen in a fresh parser of the same size:
/// history first (so it can be scrolled after reattaching), then the
/// visible screen and its modes.
pub fn snapshot(parser: &mut vt100::Parser) -> Vec<u8> {
    let mut out = Vec::new();
    let screen = parser.screen();
    let (rows, cols) = (screen.size().0.get(), screen.size().1.get());
    let history = screen.scrollback_len();
    // On the alternate screen the main screen's history is not reachable.
    if !screen.alternate_screen() && history > 0 {
        let mut offset = history;
        while offset > 0 {
            parser.screen_mut().set_scrollback(offset);
            let take = offset.min(usize::from(rows));
            for row in parser.screen().rows_formatted(0, cols).take(take) {
                out.extend_from_slice(row.as_bytes());
                out.extend_from_slice(b"\x1b[m\r\n");
            }
            offset -= take;
        }
        parser.screen_mut().set_scrollback(0);
        // Push exactly the history lines off the screen.
        out.extend(std::iter::repeat_n(b"\r\n".as_slice(), usize::from(rows) - 1).flatten());
    }
    let screen = parser.screen();
    if screen.alternate_screen() {
        out.extend_from_slice(b"\x1b[?1049h");
    }
    out.extend_from_slice(screen.state_formatted().as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::time::{Duration, Instant};

    struct TestClient {
        stream: UnixStream,
        rx: Receiver<Event>,
    }

    impl Drop for TestClient {
        /// The reader thread holds a clone of the socket; shut it down so
        /// the daemon sees the disconnect, as it would on process exit.
        fn drop(&mut self) {
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    impl TestClient {
        fn connect(path: &Path) -> Self {
            let stream = UnixStream::connect(path).unwrap();
            let mut read = stream.try_clone().unwrap();
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                while let Ok(Some(ev)) = read_frame::<_, Event>(&mut read) {
                    if tx.send(ev).is_err() {
                        break;
                    }
                }
            });
            let mut c = TestClient { stream, rx };
            c.send(Request::Hello { protocol: PROTOCOL });
            assert_eq!(c.next(), Event::Hello { protocol: PROTOCOL });
            c
        }
        fn send(&mut self, r: Request) {
            write_frame(&mut self.stream, &r).unwrap();
        }
        fn next(&self) -> Event {
            self.rx.recv_timeout(Duration::from_secs(5)).expect("event from daemon")
        }
        /// Collect events until `done` returns true; returns all output seen.
        fn until(&self, mut done: impl FnMut(&Event, &str) -> bool) -> String {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut out = String::new();
            while Instant::now() < deadline {
                let Ok(ev) = self.rx.recv_timeout(Duration::from_millis(100)) else { continue };
                if let Event::Output { data, .. } | Event::Snapshot { data, .. } = &ev {
                    out.push_str(&String::from_utf8_lossy(data));
                }
                if done(&ev, &out) {
                    return out;
                }
            }
            panic!("timeout; output so far: {out:?}");
        }
    }

    fn start() -> (TempDir, std::path::PathBuf, thread::JoinHandle<()>) {
        let dir = TempDir::new();
        let path = dir.0.join("d.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let h = thread::spawn(move || serve(listener).unwrap());
        (dir, path, h)
    }

    fn sh(script: &str) -> SpawnSpec {
        SpawnSpec { command: "/bin/sh".into(), args: vec!["-c".into(), script.into()], cwd: "/tmp".into(), env: vec![] }
    }

    #[test]
    fn spawns_streams_output_and_reports_exit_code() {
        let (_d, path, _h) = start();
        let mut c = TestClient::connect(&path);
        c.send(Request::Spawn { id: "t1".into(), spec: sh("printf hola; exit 3"), rows: 10, cols: 40 });
        let out = c.until(|ev, _| matches!(ev, Event::Exited { code: 3, .. }));
        assert!(out.contains("hola"), "{out:?}");
    }

    #[test]
    fn pty_has_requested_size_and_follows_resize() {
        let (_d, path, _h) = start();
        let mut c = TestClient::connect(&path);
        c.send(Request::Spawn {
            id: "t".into(),
            spec: sh("stty size; read x; stty size; sleep 5"),
            rows: 10,
            cols: 40,
        });
        c.until(|_, out| out.contains("10 40"));
        c.send(Request::Resize { id: "t".into(), rows: 20, cols: 50 });
        c.send(Request::Input { id: "t".into(), data: b"\r".to_vec() });
        c.until(|_, out| out.contains("20 50"));
        c.send(Request::Kill { id: "t".into() });
    }

    #[test]
    fn second_client_gets_snapshot_and_live_output() {
        let (_d, path, _h) = start();
        let mut a = TestClient::connect(&path);
        a.send(Request::Spawn { id: "s".into(), spec: sh("printf antes; read x; printf despues; sleep 5"), rows: 5, cols: 30 });
        a.until(|_, out| out.contains("antes"));

        let mut b = TestClient::connect(&path);
        b.send(Request::Attach { id: "s".into() });
        b.until(|ev, out| matches!(ev, Event::Snapshot { rows: 5, cols: 30, .. }) && out.contains("antes"));
        a.send(Request::Input { id: "s".into(), data: b"\r".to_vec() });
        b.until(|_, out| out.contains("despues"));
        a.send(Request::Kill { id: "s".into() });
    }

    #[test]
    fn processes_survive_client_disconnect() {
        let (_d, path, _h) = start();
        {
            let mut a = TestClient::connect(&path);
            a.send(Request::Spawn { id: "bg".into(), spec: sh("sleep 5"), rows: 5, cols: 20 });
            a.until(|ev, _| matches!(ev, Event::Snapshot { .. }));
        } // a disconnects
        let mut b = TestClient::connect(&path);
        b.send(Request::List);
        assert_eq!(b.next(), Event::Sessions(vec![SessionInfo { id: "bg".into(), exited: None }]));
        b.send(Request::Kill { id: "bg".into() });
        b.send(Request::List);
        assert_eq!(b.next(), Event::Sessions(vec![]));
    }

    #[test]
    fn stops_when_idle_and_on_shutdown() {
        let (_d, path, h) = start();
        {
            let _a = TestClient::connect(&path);
        }
        h.join().unwrap(); // no clients, nothing running

        let (_d, path, h) = start();
        let mut a = TestClient::connect(&path);
        a.send(Request::Spawn { id: "x".into(), spec: sh("sleep 30"), rows: 5, cols: 20 });
        a.until(|ev, _| matches!(ev, Event::Snapshot { .. }));
        a.send(Request::Shutdown);
        h.join().unwrap();
    }

    #[test]
    fn agent_states_reach_every_client_and_are_kept() {
        let (_d, path, _h) = start();
        let a = TestClient::connect(&path);
        // What `deck hook` does: connect, say hello, report, leave.
        crate::client::send_agent(&path, &Request::Agent { id: "t".into(), state: AgentState::Idle, session: Some("s1".into()) })
            .unwrap();
        assert_eq!(a.next(), Event::Agent { id: "t".into(), state: AgentState::Idle, session: Some("s1".into()) });
        crate::client::send_agent(&path, &Request::Agent { id: "t".into(), state: AgentState::Waiting, session: None }).unwrap();
        assert_eq!(a.next(), Event::Agent { id: "t".into(), state: AgentState::Waiting, session: Some("s1".into()) }, "session kept");
        let mut b = TestClient::connect(&path);
        b.send(Request::Agents);
        assert_eq!(b.next(), Event::Agents(vec![("t".into(), AgentState::Waiting, Some("s1".into()))]));
        b.send(Request::Kill { id: "t".into() });
        b.send(Request::Agents);
        assert_eq!(b.next(), Event::Agents(vec![]));
    }

    #[test]
    fn spawn_error_is_reported() {
        let (_d, path, _h) = start();
        let mut c = TestClient::connect(&path);
        let spec = SpawnSpec { command: "/no/existe".into(), args: vec![], cwd: "/tmp".into(), env: vec![] };
        c.send(Request::Spawn { id: "e".into(), spec, rows: 5, cols: 20 });
        assert!(matches!(c.next(), Event::Error { .. }));
    }

    #[test]
    fn snapshot_carries_history() {
        let mut p = vt100::Parser::new(nz(5), nz(20), 100);
        for i in 1..=20 {
            p.process(format!("\x1b[3{}mlinea {i}\x1b[m\r\n", i % 8).as_bytes());
        }
        p.process(b"$ ");
        let mut q = vt100::Parser::new(nz(5), nz(20), 100);
        q.process(&snapshot(&mut p));
        assert_eq!(p.screen().scrollback(), 0, "daemon view untouched");
        assert_eq!(q.screen().scrollback_len(), p.screen().scrollback_len());
        assert_eq!(q.screen().contents(), p.screen().contents());
        assert_eq!(q.screen().cursor_position(), p.screen().cursor_position());
        for off in [1, 7, 16] {
            p.screen_mut().set_scrollback(off);
            q.screen_mut().set_scrollback(off);
            assert_eq!(q.screen().contents(), p.screen().contents(), "offset {off}");
        }
        assert_eq!(q.screen().cell(0, 0).unwrap().fgcolor(), vt100::Color::Idx(1), "colors kept");
    }

    #[test]
    fn snapshot_restores_alternate_screen() {
        let mut p = vt100::Parser::new(nz(5), nz(20), 0);
        p.process(b"\x1b[?1049h\x1b[31malt");
        let mut q = vt100::Parser::new(nz(5), nz(20), 0);
        q.process(&snapshot(&mut p));
        assert!(q.screen().alternate_screen());
        assert_eq!(q.screen().contents(), p.screen().contents());
        assert_eq!(q.screen().cell(0, 0).unwrap().fgcolor(), vt100::Color::Idx(1));
    }
}
