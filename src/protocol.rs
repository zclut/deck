//! Messages between the TUI (client) and `deck daemon`, which owns the PTYs.
//! Each frame is a big-endian u32 length followed by a postcard payload.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Bump on any change. New messages go at the end of the enums, so a
/// daemon speaking an older protocol (down to `MIN_PROTOCOL`) still works,
/// just without the newer features.
pub const PROTOCOL: u32 = 2;
pub const MIN_PROTOCOL: u32 = 1;

/// Protocol 2: agent state reported by `deck hook`.
pub const AGENTS_SINCE: u32 = 2;

/// What an agent in a tab is doing, as its hooks report it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AgentState {
    /// Started, nothing asked yet.
    Idle,
    Working,
    /// Needs you: a permission prompt or a question.
    Waiting,
    /// Finished its turn.
    Done,
}

const MAX_FRAME: usize = 16 * 1024 * 1024;

pub type TabId = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnSpec {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Hello { protocol: u32 },
    List,
    /// Start a process. If `id` is already running this behaves like `Attach`;
    /// if it exited, it is replaced.
    Spawn { id: TabId, spec: SpawnSpec, rows: u16, cols: u16 },
    /// Subscribe to output; the daemon answers with a `Snapshot`.
    Attach { id: TabId },
    Input { id: TabId, data: Vec<u8> },
    Resize { id: TabId, rows: u16, cols: u16 },
    /// Kill the process (if alive) and forget the session.
    Kill { id: TabId },
    /// Kill everything and stop the daemon.
    Shutdown,
    // ── protocol 2 ──
    /// From `deck hook`: the agent in tab `id` changed state.
    Agent { id: TabId, state: AgentState, session: Option<String> },
    /// Ask for every known agent state (answer: `Agents`).
    Agents,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: TabId,
    pub exited: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Hello { protocol: u32 },
    Sessions(Vec<SessionInfo>),
    /// Escape sequences that rebuild the current screen in a fresh parser.
    Snapshot { id: TabId, rows: u16, cols: u16, data: Vec<u8> },
    Output { id: TabId, data: Vec<u8> },
    Exited { id: TabId, code: i32 },
    Error { msg: String },
    // ── protocol 2 ──
    /// Sent to every client when a hook reports.
    Agent { id: TabId, state: AgentState, session: Option<String> },
    Agents(Vec<(TabId, AgentState, Option<String>)>),
}

pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let bytes = postcard::to_allocvec(msg).map_err(io::Error::other)?;
    w.write_all(&(bytes.len() as u32).to_be_bytes())?;
    w.write_all(&bytes)?;
    w.flush()
}

/// `Ok(None)` on a clean EOF between frames.
pub fn read_frame<R: Read, T: DeserializeOwned>(r: &mut R) -> io::Result<Option<T>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("frame of {len} bytes")));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    postcard::from_bytes(&buf).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// `$DECK_SOCKET`, or `$TMPDIR/deck-<uid>/deck.sock` (directory created 0700).
pub fn socket_path() -> io::Result<PathBuf> {
    if let Ok(p) = std::env::var("DECK_SOCKET") {
        return Ok(PathBuf::from(p));
    }
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("deck-{uid}"));
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(dir.join("deck.sock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frames_roundtrip() {
        let msgs = vec![
            Request::Hello { protocol: PROTOCOL },
            Request::Input { id: "t".into(), data: vec![0, 1, 0x1b, 255] },
            Request::Spawn {
                id: "a#b".into(),
                spec: SpawnSpec {
                    command: "sh".into(),
                    args: vec!["-c".into(), "echo hí".into()],
                    cwd: "/tmp".into(),
                    env: vec![("K".into(), "V".into())],
                },
                rows: 24,
                cols: 80,
            },
        ];
        let mut buf = Vec::new();
        for m in &msgs {
            write_frame(&mut buf, m).unwrap();
        }
        let mut r = Cursor::new(buf);
        for m in &msgs {
            assert_eq!(read_frame::<_, Request>(&mut r).unwrap().as_ref(), Some(m));
        }
        assert_eq!(read_frame::<_, Request>(&mut r).unwrap(), None);
    }

    #[test]
    fn rejects_huge_frames() {
        let mut r = Cursor::new(u32::MAX.to_be_bytes().to_vec());
        assert!(read_frame::<_, Event>(&mut r).is_err());
    }

    #[test]
    fn truncated_frame_is_an_error() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &Event::Exited { id: "x".into(), code: 1 }).unwrap();
        buf.pop();
        assert!(read_frame::<_, Event>(&mut Cursor::new(buf)).is_err());
    }
}
