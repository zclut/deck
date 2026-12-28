//! What changes on disk, told by the system (FSEvents) instead of asking
//! git over and over: the files of the workspace shown, the git folder of
//! every project and Deck's own list of them.

use std::collections::{BTreeSet, HashMap};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use core_foundation::array::CFArray;
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{Backend, Res};

// ── the system's ────────────────────────────────────────────────────────

type Stream = *mut c_void;
type Callback = extern "C" fn(Stream, *mut c_void, usize, *mut c_void, *const u32, *const u64);

#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    describe: *const c_void,
}

const SINCE_NOW: u64 = u64::MAX;
/// The first change is told at once, the ones after it together.
const NO_DEFER: u32 = 2;
/// Some changes were not told one by one: anything under the path.
const MUST_SCAN: u32 = 1;

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(alloc: *const c_void, cb: Callback, ctx: *const Context, paths: *const c_void, since: u64, latency: f64, flags: u32) -> Stream;
    fn FSEventStreamSetDispatchQueue(s: Stream, queue: *mut c_void);
    fn FSEventStreamStart(s: Stream) -> u8;
    fn FSEventStreamStop(s: Stream);
    fn FSEventStreamInvalidate(s: Stream);
    fn FSEventStreamRelease(s: Stream);
}
unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_sync_f(queue: *mut c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(queue: *mut c_void);
}

type Tell = Box<dyn Fn(Vec<(PathBuf, bool)>) + Send>;

/// Folders being watched, until dropped.
struct Watch {
    stream: Stream,
    queue: *mut c_void,
    tell: *mut Tell,
}

// SAFETY: the stream is only touched to stop it, by whoever owns it; its
// callback runs on its own queue.
unsafe impl Send for Watch {}

extern "C" fn changed(_: Stream, info: *mut c_void, n: usize, paths: *mut c_void, flags: *const u32, _: *const u64) {
    // SAFETY: `info` is the `Tell` that lives as long as the stream; the
    // system gives `n` paths and flags.
    let (tell, paths, flags) = unsafe { (&*(info as *const Tell), std::slice::from_raw_parts(paths as *const *const c_char, n), std::slice::from_raw_parts(flags, n)) };
    let list = paths
        .iter()
        .zip(flags)
        .map(|(p, f)| {
            let p = unsafe { CStr::from_ptr(*p) };
            (PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(p.to_bytes())), f & MUST_SCAN != 0)
        })
        .collect();
    tell(list);
}

extern "C" fn nothing(_: *mut c_void) {}

impl Watch {
    /// `latency`: seconds in which changes are gathered.
    fn new(paths: &BTreeSet<PathBuf>, latency: f64, tell: Tell) -> Option<Self> {
        let list: Vec<CFString> = paths.iter().filter_map(|p| p.to_str()).map(CFString::new).collect();
        if list.is_empty() {
            return None;
        }
        let list = CFArray::from_CFTypes(&list);
        let label = CString::new("deck.watch").unwrap();
        // SAFETY: every pointer given lives until `drop`, which stops the
        // stream and waits for its queue before freeing them.
        unsafe {
            let tell = Box::into_raw(Box::new(tell));
            let ctx = Context { version: 0, info: tell.cast(), retain: std::ptr::null(), release: std::ptr::null(), describe: std::ptr::null() };
            let stream = FSEventStreamCreate(std::ptr::null(), changed, &ctx, list.as_concrete_TypeRef().cast(), SINCE_NOW, latency, NO_DEFER);
            if stream.is_null() {
                drop(Box::from_raw(tell));
                return None;
            }
            let queue = dispatch_queue_create(label.as_ptr(), std::ptr::null());
            FSEventStreamSetDispatchQueue(stream, queue);
            let w = Watch { stream, queue, tell };
            (FSEventStreamStart(stream) != 0).then_some(w)
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: made in `new`, freed only here; no callback runs once its
        // queue is empty after stopping.
        unsafe {
            FSEventStreamStop(self.stream);
            FSEventStreamInvalidate(self.stream);
            FSEventStreamRelease(self.stream);
            dispatch_sync_f(self.queue, std::ptr::null_mut(), nothing);
            dispatch_release(self.queue);
            drop(Box::from_raw(self.tell));
        }
    }
}

// ── what a change means ─────────────────────────────────────────────────

/// What the page has to look at again.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct News {
    /// Files of the workspace shown.
    files: bool,
    /// Its commits, branches or staged changes.
    git: bool,
    /// The projects, or a branch or worktree of any of them.
    tree: bool,
}

#[derive(Default, Clone, PartialEq)]
struct Places {
    /// The workspace shown, its real path.
    ws: Option<PathBuf>,
    /// Its git folders: a worktree has its own and the repository's.
    ws_git: Vec<PathBuf>,
    /// Git folders of every project.
    gits: BTreeSet<PathBuf>,
    config: PathBuf,
}

/// Folders that change all the time and nothing here shows.
fn quiet(rest: &Path) -> bool {
    let first = rest.components().next().and_then(|c| c.as_os_str().to_str());
    matches!(first, Some("objects" | "lfs" | "fsmonitor--daemon"))
}

impl Places {
    /// `ignored`: folders of the workspace git ignores and that are not
    /// unfolded in the explorer.
    fn news(&self, path: &Path, all: bool, ignored: &[PathBuf]) -> News {
        if let Some((git, rest)) = self.gits.iter().chain(&self.ws_git).filter_map(|g| Some((g, path.strip_prefix(g).ok()?))).max_by_key(|(g, _)| g.components().count()) {
            if quiet(rest) && !all {
                return News::default();
            }
            return News { files: false, git: self.ws_git.contains(git), tree: true };
        }
        if path.starts_with(&self.config) {
            return News { tree: path == self.config || all, ..News::default() };
        }
        let Some(rest) = self.ws.as_ref().and_then(|w| path.strip_prefix(w).ok()) else {
            // Something lost above what is watched.
            return if all { News { files: true, git: true, tree: true } } else { News::default() };
        };
        let hidden = !all && ignored.iter().any(|i| rest.starts_with(i));
        // A repository inside this one: only its files matter.
        let inner = rest.components().any(|c| c == Component::Normal(".git".as_ref()));
        News { files: !hidden && !inner, git: false, tree: false }
    }
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.into())
}

/// The git folder of a checkout and, for a worktree, the repository's.
pub fn git_dirs(dir: &Path) -> Vec<PathBuf> {
    let Some(root) = deck::state::repo_root(dir) else { return vec![] };
    let at = root.join(".git");
    if at.is_dir() {
        return vec![real(&at)];
    }
    let Some(own) = std::fs::read_to_string(&at).ok().and_then(|t| Some(root.join(t.strip_prefix("gitdir:")?.trim()))) else { return vec![] };
    let common = std::fs::read_to_string(own.join("commondir")).ok().map(|c| real(&own.join(c.trim())));
    std::iter::once(real(&own)).chain(common).collect()
}

// ── keeping it up ───────────────────────────────────────────────────────

#[derive(Default)]
struct Now {
    places: Places,
    watch: Option<Watch>,
}

#[derive(Default)]
pub struct Watcher {
    now: Mutex<Now>,
    /// Ignored folders not unfolded, by workspace (its real path).
    ignored: Mutex<HashMap<PathBuf, Vec<PathBuf>>>,
}

impl Watcher {
    /// What the explorer of `ws` shows closed: changes there are not news.
    pub fn ignores(&self, ws: &Path, ignored: &[String], open: &[String]) {
        let list = ignored.iter().filter_map(|p| p.strip_suffix('/')).filter(|p| !open.iter().any(|o| Path::new(o).starts_with(p))).map(PathBuf::from).collect();
        self.ignored.lock().unwrap().insert(real(ws), list);
    }
}

/// How long changes are gathered before telling them.
const LATENCY: f64 = 0.4;

/// Watch what the page shows: `ws` is its workspace. Says whether the
/// system will tell the changes; if not, the page has to keep looking.
#[tauri::command]
pub async fn watch(app: AppHandle, b: State<'_, Backend>, w: State<'_, Watcher>, ws: Option<PathBuf>) -> Res<bool> {
    let (projects, _) = b.load()?;
    let ws = ws.map(|p| real(&deck::state::expand_home(&p))).filter(|p| p.is_dir());
    let folders = projects.iter().flat_map(|p| &p.folders).map(|f| deck::state::expand_home(&f.repo_path));
    let places = Places {
        ws_git: ws.as_deref().map(git_dirs).unwrap_or_default(),
        gits: folders.flat_map(|f| git_dirs(&f)).collect(),
        ws,
        config: real(&b.config_dir),
    };
    let mut now = w.now.lock().unwrap();
    if now.watch.is_some() && now.places == places {
        return Ok(true);
    }
    let paths: BTreeSet<PathBuf> = places.ws.iter().chain(&places.ws_git).chain(&places.gits).chain([&places.config]).filter(|p| p.exists()).cloned().collect();
    let at = places.clone();
    let tell: Tell = Box::new(move |list| {
        let w = app.state::<Watcher>();
        let ignored = at.ws.as_ref().and_then(|p| w.ignored.lock().unwrap().get(p).cloned()).unwrap_or_default();
        let news = list.iter().fold(News::default(), |n, (p, all)| {
            let x = at.news(p, *all, &ignored);
            News { files: n.files || x.files, git: n.git || x.git, tree: n.tree || x.tree }
        });
        if news != News::default() {
            let _ = app.emit("disk", news);
        }
    });
    now.watch = Watch::new(&paths, LATENCY, tell);
    now.places = places;
    Ok(now.watch.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn what_each_change_means() {
        let p = Places {
            ws: Some("/w/a".into()),
            ws_git: vec!["/w/r/.git/worktrees/a".into(), "/w/r/.git".into()],
            gits: ["/w/r/.git".into(), "/w/o/.git".into()].into(),
            config: "/c".into(),
        };
        let ignored = ["target".into()];
        let is = |path: &str, files, git, tree| assert_eq!(p.news(Path::new(path), false, &ignored), News { files, git, tree }, "{path}");
        is("/w/a/src", true, false, false);
        is("/w/a", true, false, false);
        is("/w/a/target/debug", false, false, false);
        is("/w/a/targets", true, false, false);
        is("/w/a/inner/.git/refs", false, false, false);
        is("/w/r/.git/worktrees/a", false, true, true);
        is("/w/r/.git/refs/heads", false, true, true);
        is("/w/r/.git/objects/ab", false, false, false);
        is("/w/o/.git", false, false, true);
        is("/c", false, false, true);
        is("/c/trash", false, false, false);
        assert_eq!(p.news(Path::new("/w"), true, &ignored), News { files: true, git: true, tree: true });
        assert!(p.news(Path::new("/w/a/target"), true, &ignored).files);
    }

    #[test]
    fn the_system_tells() {
        let dir = std::env::temp_dir().join(format!("deck-watch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let at = real(&dir);
        let (tx, rx) = mpsc::channel();
        let w = Watch::new(&[at.clone()].into(), 0.05, Box::new(move |l| tx.send(l).unwrap())).unwrap();
        let sub = at.join("sub");
        // Right after starting, a change may come before it is ready.
        let told = (0..40).any(|n| {
            std::fs::write(sub.join(format!("f{n}")), "x").unwrap();
            rx.recv_timeout(Duration::from_millis(250)).is_ok_and(|l| l.iter().any(|(p, _)| p.starts_with(&sub)))
        });
        assert!(told);
        drop(w);
        while rx.try_recv().is_ok() {}
        std::fs::write(sub.join("after"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn git_folders_of_a_worktree() {
        let dir = std::env::temp_dir().join(format!("deck-watch-git-{}", std::process::id()));
        let repo = dir.join("r");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |a: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(a).output().unwrap().status.success());
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "x"]);
        git(&["worktree", "add", "-q", "../w", "-b", "w"]);
        let main = real(&repo.join(".git"));
        assert_eq!(git_dirs(&repo), std::slice::from_ref(&main));
        assert_eq!(git_dirs(&dir.join("w")), [main.join("worktrees/w"), main]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
