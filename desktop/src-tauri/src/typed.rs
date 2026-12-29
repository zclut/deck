//! Agents the user started by typing `claude` or `codex` in a console (or
//! with a saved command), without Deck's own agent tabs. Deck gave them no
//! hooks: they are found among the processes in the foreground of its
//! consoles, and their state is read from what they write themselves.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use deck::hooks::TAB_ENV;
use deck::protocol::AgentState;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

use crate::chat::{self, Agent};
use crate::{Backend, agent_str, ports};

#[derive(Debug, Clone)]
pub struct Typed {
    pub agent: Agent,
    pid: i32,
    /// Where it keeps its files.
    pub root: PathBuf,
    pub session: Option<String>,
    /// Codex's conversation.
    pub file: Option<PathBuf>,
    state: AgentState,
    /// Size of `file` when its state was read.
    len: u64,
    /// Looks without finding `file`.
    misses: u32,
}

// ── processes ───────────────────────────────────────────────────────────

pub type Info = libc::proc_bsdinfo;

pub fn info(pid: i32) -> Option<Info> {
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: a plain C struct, filled by the system up to its size.
    let mut i: libc::proc_bsdinfo = unsafe { zeroed() };
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut i).cast(), size) };
    (n == size).then_some(i)
}

/// It has the keyboard of its console: not something it runs inside.
fn in_front(i: &libc::proc_bsdinfo) -> bool {
    i.e_tpgid != 0 && i.e_tpgid == i.pbi_pgid
}

pub fn name(i: &libc::proc_bsdinfo) -> String {
    i.pbi_comm.iter().take_while(|c| **c != 0).map(|c| *c as u8 as char).collect()
}

/// Opened by a daemon of Deck, and not in a tmux or the like, which keeps
/// the environment of the console it was first started in.
fn from_deck(i: &libc::proc_bsdinfo) -> bool {
    let mut up = i.pbi_ppid as i32;
    for _ in 0..12 {
        let Some(p) = info(up).filter(|_| up > 1) else { return false };
        if name(&p).starts_with("deck") {
            return true;
        }
        up = p.pbi_ppid as i32;
    }
    false
}

/// Processes known not to be in a console of Deck, by pid and when each
/// started: what they were started with never changes.
type Others = HashMap<i32, u64>;

pub type Words = Vec<Vec<u8>>;

/// A process's program, arguments and environment.
pub fn started_with(pid: i32) -> Option<(Words, Words)> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut buf = vec![0u8; 1 << 20];
    let mut n = buf.len();
    // SAFETY: the system writes at most `n` bytes in `buf`.
    let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut n, std::ptr::null_mut(), 0) };
    if r != 0 || n < 4 {
        return None;
    }
    let argc = i32::from_ne_bytes(buf[..4].try_into().ok()?) as usize;
    // The program's path, padded with zeros, then the arguments.
    let rest = &buf[4..n];
    let end = rest.iter().position(|b| *b == 0)?;
    let from = end + rest[end..].iter().position(|b| *b != 0)?;
    let mut all = rest[from..].split(|b| *b == 0).map(<[u8]>::to_vec);
    let mut args = vec![rest[..end].to_vec()];
    args.extend(all.by_ref().take(argc));
    Some((args, all.take_while(|e| !e.is_empty()).collect()))
}

pub fn var(env: &[Vec<u8>], key: &str) -> Option<PathBuf> {
    let at = [key.as_bytes(), b"="].concat();
    env.iter().find_map(|e| e.strip_prefix(at.as_slice())).filter(|v| !v.is_empty()).map(|v| PathBuf::from(OsStr::from_bytes(v)))
}

/// `codex` as a conversation: not `codex exec`, `codex login`…
fn is_codex(args: &[Vec<u8>]) -> bool {
    let named = args.iter().take(2).any(|a| Path::new(OsStr::from_bytes(a)).file_name() == Some(OsStr::new("codex")));
    const OTHER: [&str; 12] = ["exec", "e", "review", "login", "logout", "mcp", "mcp-server", "app-server", "completion", "apply", "a", "sandbox"];
    named && !args.get(2).is_some_and(|a| OTHER.iter().any(|o| o.as_bytes() == a.as_slice()))
}

fn claude_status(root: &Path, pid: i32) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(root.join("sessions").join(format!("{pid}.json"))).ok()?).ok()?;
    (v["kind"] == "interactive").then_some(v)
}

pub fn all_pids() -> Vec<i32> {
    let mut pids = vec![0i32; 8192];
    // SAFETY: the system writes at most that many bytes.
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
    pids.truncate(n.max(0) as usize);
    pids
}

/// The agent in front of each console: tab → it.
fn scan(before: &HashMap<String, Typed>, others: &mut Others) -> HashMap<String, Typed> {
    let me = unsafe { libc::getuid() };
    let mut all = HashMap::new();
    let mut still = Others::new();
    for pid in all_pids() {
        let Some(i) = info(pid).filter(|i| i.pbi_uid == me && in_front(i)) else { continue };
        let born = i.pbi_start_tvsec * 1_000_000 + i.pbi_start_tvusec;
        if others.get(&pid) == Some(&born) {
            still.insert(pid, born);
            continue;
        }
        let Some((args, env)) = started_with(pid) else { continue };
        let Some(tab) = var(&env, TAB_ENV).map(|t| t.to_string_lossy().into_owned()) else {
            still.insert(pid, born);
            continue;
        };
        if all.contains_key(&tab) || !from_deck(&i) {
            continue;
        }
        let old = before.get(&tab).filter(|t| t.pid == pid);
        let root = var(&env, "CLAUDE_CONFIG_DIR").unwrap_or_else(|| chat::root("CLAUDE_CONFIG_DIR", ".claude"));
        if let Some(v) = claude_status(&root, pid) {
            let session = v["sessionId"].as_str().map(str::to_string);
            let state = claude_state(&v, old.map(|t| t.state));
            all.insert(tab, Typed { agent: Agent::Claude, pid, root, session, file: None, state, len: 0, misses: 0 });
        } else if is_codex(&args) {
            let root = var(&env, "CODEX_HOME").unwrap_or_else(|| chat::root("CODEX_HOME", ".codex"));
            let mut t = old.cloned().unwrap_or(Typed { agent: Agent::Codex, pid, root, session: None, file: None, state: AgentState::Idle, len: 0, misses: 0 });
            t.follow_codex(UNIX_EPOCH + Duration::from_secs(i.pbi_start_tvsec));
            all.insert(tab, t);
        }
    }
    *others = still;
    all
}

/// Its own words → ours. `before`: what it was.
fn claude_state(v: &Value, before: Option<AgentState>) -> AgentState {
    match v["status"].as_str() {
        Some("busy") => AgentState::Working,
        Some("waiting") => AgentState::Waiting,
        // Nothing asked yet, or finished with it.
        _ if v["promptedAt"].is_null() && matches!(before, None | Some(AgentState::Idle)) => AgentState::Idle,
        _ => AgentState::Done,
    }
}

impl Typed {
    /// Codex tells nothing about itself, but its conversation has when each
    /// turn starts and ends.
    fn follow_codex(&mut self, since: SystemTime) {
        // It has none until its first message: seldom looked for after a while.
        if self.file.is_none() && (self.misses < 10 || self.misses.is_multiple_of(10)) {
            let open = ports::lsof(&["-p", &self.pid.to_string(), "-Ffn"]);
            let names = |fd: &str| {
                let mut at = false;
                open.lines().filter_map(move |l| {
                    if let Some(f) = l.strip_prefix('f') {
                        at = fd.is_empty() || f == fd;
                    }
                    l.strip_prefix('n').filter(|_| at).map(PathBuf::from)
                }).collect::<Vec<_>>()
            };
            self.file = names("")
                .into_iter()
                .find(|p| p.starts_with(self.root.join("sessions")) && p.extension().is_some_and(|e| e == "jsonl"))
                .or_else(|| chat::codex_since(&self.root, names("cwd").first()?, since));
        }
        let Some(file) = &self.file else {
            self.misses += 1;
            return;
        };
        let len = std::fs::metadata(file).map_or(0, |m| m.len());
        if len != self.len {
            self.len = len;
            match chat::codex_busy(file) {
                Some(true) => self.state = AgentState::Working,
                Some(false) => self.state = AgentState::Done,
                None => {}
            }
        }
    }
}

// ── telling the page ────────────────────────────────────────────────────

/// Is the agent typed in tab `id` still there? What is written for it would
/// otherwise run in the shell under it.
pub fn alive(b: &Backend, id: &str) -> bool {
    let pid = b.typed.lock().unwrap().get(id).map(|t| t.pid);
    pid.and_then(info).is_some_and(|i| in_front(&i))
}

fn look(app: &AppHandle, others: &mut Others) {
    let b = app.state::<Backend>();
    let before = b.typed.lock().unwrap().clone();
    let mut now = scan(&before, others);
    if now.is_empty() && before.is_empty() {
        return;
    }
    // Deck's own agent tabs tell their state with hooks.
    let Ok((projects, _)) = b.load() else { return };
    let tabs = projects.iter().flat_map(|p| &p.folders).flat_map(|f| &f.workspaces).flat_map(|w| &w.tabs);
    let ours: Vec<&str> = tabs.filter(|t| chat::chat_agent(t).is_none()).map(|t| t.id.as_str()).collect();
    now.retain(|id, _| ours.contains(&id.as_str()));

    let mut news = vec![];
    let mut reload = false;
    {
        let mut agents = b.agents.lock().unwrap();
        for (id, t) in &now {
            let old = before.get(id);
            let same = old.is_some_and(|o| o.pid == t.pid);
            reload |= !same;
            if !same || old.is_some_and(|o| o.state != t.state) {
                agents.insert(id.clone(), t.state);
                if same {
                    news.push(("agent", json!({ "id": id, "state": agent_str(t.state) })));
                }
            }
            if old.is_some_and(|o| o.pid != t.pid) {
                news.push(("agent-gone", json!({ "id": id })));
            }
        }
        for id in before.keys().filter(|id| !now.contains_key(*id)) {
            agents.remove(id);
            news.push(("agent-gone", json!({ "id": id })));
            reload = true;
        }
    }
    *b.typed.lock().unwrap() = now;
    for (what, v) in news {
        let _ = app.emit(what, v);
    }
    if reload {
        let _ = app.emit("sessions", ());
    }
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut others = Others::new();
        loop {
            let b = app.state::<Backend>();
            if b.sessions.lock().unwrap().values().any(Option::is_none) {
                look(&app, &mut others);
            }
            std::thread::sleep(Duration::from_secs(if b.awake() { 1 } else { 2 }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_process() {
        let me = std::process::id() as i32;
        let (args, env) = started_with(me).unwrap();
        assert_eq!(args.len(), std::env::args().count() + 1);
        assert_eq!(var(&env, "PATH").unwrap().as_os_str(), std::env::var_os("PATH").unwrap());
        assert!(var(&env, "PAT").is_none());
        assert_eq!(info(me).unwrap().pbi_pid, me as u32);
        assert!(info(-5).is_none());
    }

    #[test]
    fn which_codex() {
        let is = |a: &[&str]| is_codex(&a.iter().map(|s| s.as_bytes().to_vec()).collect::<Vec<_>>());
        assert!(is(&["/opt/x/codex", "codex"]) && is(&["/opt/x/codex", "codex", "--yolo"]) && is(&["/opt/x/codex", "codex", "resume"]));
        assert!(!is(&["/opt/x/codex", "codex", "exec", "hi"]) && !is(&["/bin/cat", "cat", "codex"]) && !is(&["/opt/codex-tool", "codex-tool"]));
    }

    #[test]
    fn claude_states() {
        let s = |v: Value, b| claude_state(&v, b);
        assert_eq!(s(json!({"status":"idle"}), None), AgentState::Idle);
        assert_eq!(s(json!({"status":"busy"}), None), AgentState::Working);
        assert_eq!(s(json!({"status":"waiting"}), None), AgentState::Waiting);
        assert_eq!(s(json!({"status":"idle"}), Some(AgentState::Working)), AgentState::Done);
        assert_eq!(s(json!({"status":"idle","promptedAt":1}), None), AgentState::Done);
    }

    /// By hand: a real `claude` typed in the shell of a daemon of its own
    /// (DECK_SOCKET), against a made-up API (its variables are in FAKE_ENV).
    #[test]
    #[ignore]
    fn a_real_one() {
        use deck::protocol::{Request, SpawnSpec, read_frame, write_frame};
        let env: Vec<(String, String)> = serde_json::from_str(&std::env::var("FAKE_ENV").unwrap()).unwrap();
        let mut c = std::os::unix::net::UnixStream::connect(std::env::var("DECK_SOCKET").unwrap()).unwrap();
        let mut r = c.try_clone().unwrap();
        std::thread::spawn(move || while let Ok(Some(_)) = read_frame::<_, deck::protocol::Event>(&mut r) {});
        let cwd = PathBuf::from(std::env::var("FAKE_WS").unwrap());
        let spec = SpawnSpec { command: "/bin/zsh".into(), args: vec!["-f".into()], cwd, env };
        write_frame(&mut c, &Request::Spawn { id: "t".into(), spec, rows: 40, cols: 100 }).unwrap();
        let mut put = |s: &str| write_frame(&mut c, &Request::Input { id: "t".into(), data: s.as_bytes().to_vec() }).unwrap();
        let mut now = HashMap::new();
        let mut watch = |secs: u64| {
            let mut seen = vec![];
            for _ in 0..secs * 10 {
                now = scan(&now, &mut Others::new());
                let s = now.get("t").map(|t| (t.agent, t.state, t.session.as_ref().is_some_and(|s| chat::claude_file(&t.root, s).is_some()) || t.file.is_some()));
                if seen.last() != Some(&s) {
                    seen.push(s);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            seen
        };
        println!("shell      {:?}", watch(1));
        put("codex\r");
        println!("codex      {:?}", watch(8));
        put("claude --permission-mode default\r");
        println!("typed      {:?}", watch(6));
        put("hello");
        watch(1);
        put("\r");
        println!("asked      {:?}", watch(4));
        put("RUNIT");
        watch(1);
        put("\r");
        println!("permission {:?}", watch(4));
        put("1");
        println!("allowed    {:?}", watch(4));
        put("ASKONE");
        watch(1);
        put("\r");
        println!("question   {:?}", watch(4));
        put("\x1b");
        watch(1);
        put("/exit\r");
        println!("left       {:?}", watch(4));
        let t = std::time::Instant::now();
        scan(&HashMap::new(), &mut Others::new());
        println!("a scan     {:?}", t.elapsed());
        write_frame(&mut c, &Request::Shutdown).unwrap();
    }
}
