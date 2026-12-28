//! The ports being listened on by programs that run inside a workspace,
//! whoever started them (a console here or any other).

use std::path::{Path, PathBuf};
use std::process::Command;

use deck::state;
use serde::Serialize;
use tauri::State;

use crate::{Backend, Res, err};

/// From here on the system hands them out: editors' and agents' own
/// channels, not servers someone would open.
const EPHEMERAL: u16 = 49152;

#[derive(Debug, PartialEq, Serialize)]
pub struct Port {
    /// The workspace's path, as `tree` gives it.
    ws: PathBuf,
    port: u16,
    program: String,
}

pub fn lsof(args: &[&str]) -> String {
    let bin = if Path::new("/usr/sbin/lsof").exists() { "/usr/sbin/lsof" } else { "lsof" };
    // It fails when some process is gone, with the rest well listed.
    Command::new(bin).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// `lsof -Fpcn` of listening sockets → (pid, program, port).
fn listening(out: &str) -> Vec<(u32, String, u16)> {
    let (mut pid, mut program, mut all) = (0, String::new(), vec![]);
    for l in out.lines().filter(|l| l.is_char_boundary(1)) {
        let (k, v) = l.split_at(1);
        match k {
            "p" => pid = v.parse().unwrap_or(0),
            "c" => program = v.replace("\\x20", " "),
            "n" => {
                if let Some(port) = v.rsplit(':').next().and_then(|p| p.parse().ok()).filter(|p| *p < EPHEMERAL) {
                    all.push((pid, program.clone(), port));
                }
            }
            _ => {}
        }
    }
    all.sort();
    all.dedup();
    all
}

/// The folder a process runs in, asked to the system.
fn folder(pid: u32) -> Option<PathBuf> {
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    // SAFETY: a plain C struct, filled by the system up to its size.
    let mut i: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let n = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut i).cast(), size) };
    let path: Vec<u8> = i.pvi_cdir.vip_path.iter().flatten().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    (n == size && !path.is_empty()).then(|| PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(path)))
}

/// The workspace `dir` is in: the deepest, as worktrees can be inside a repo.
fn owner<'a>(dir: &Path, spaces: &'a [(PathBuf, PathBuf)]) -> Option<&'a PathBuf> {
    spaces.iter().filter(|(real, _)| dir.starts_with(real)).max_by_key(|(real, _)| real.components().count()).map(|(_, ws)| ws)
}

#[tauri::command]
pub async fn ports_list(b: State<'_, Backend>) -> Res<Vec<Port>> {
    let (projects, _) = b.load()?;
    let spaces: Vec<(PathBuf, PathBuf)> = projects
        .iter()
        .flat_map(|p| &p.folders)
        .flat_map(|f| &f.workspaces)
        .map(|w| {
            let full = state::expand_home(&w.path);
            (full.canonicalize().unwrap_or(full), w.path.clone())
        })
        .collect();
    tauri::async_runtime::spawn_blocking(move || {
        let open = listening(&lsof(&["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]));
        if open.is_empty() {
            return vec![];
        }
        let mut all: Vec<Port> = open
            .into_iter()
            .filter_map(|(pid, program, port)| Some(Port { ws: owner(&folder(pid)?, &spaces)?.clone(), port, program }))
            .collect();
        all.sort_by(|a, b| (&a.ws, a.port).cmp(&(&b.ws, b.port)));
        // A server and its workers share the port.
        all.dedup_by(|a, b| a.ws == b.ws && a.port == b.port);
        all
    })
    .await
    .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lsof() {
        let out = "p10\ncnode\nf3\nn*:3000\nf4\nn[::1]:3000\np11\ncMy\\x20App\nf1\nn127.0.0.1:60000\nf2\nn127.0.0.1:8080\n";
        assert_eq!(listening(out), [(10, "node".into(), 3000), (11, "My App".into(), 8080)]);
        let s = [("/r".into(), "main".into()), ("/r/wt/x".into(), "x".into())];
        assert_eq!(owner(Path::new("/r/wt/x/web"), &s).unwrap(), Path::new("x"));
        assert_eq!(owner(Path::new("/r/web"), &s).unwrap(), Path::new("main"));
        assert!(owner(Path::new("/rest"), &s).is_none());
    }

    /// A real server, in a folder of its own.
    #[test]
    fn finds_a_real_port() {
        let l = (20000..EPHEMERAL).find_map(|p| std::net::TcpListener::bind(("127.0.0.1", p)).ok()).unwrap();
        let (me, port) = (std::process::id(), l.local_addr().unwrap().port());
        let open = listening(&lsof(&["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]));
        assert!(open.iter().any(|o| o.0 == me && o.2 == port));
        assert_eq!(folder(me).unwrap(), std::env::current_dir().unwrap().canonicalize().unwrap());
        assert!(folder(u32::MAX).is_none());
    }
}
