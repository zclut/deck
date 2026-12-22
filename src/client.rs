//! TUI side of the daemon connection: connect (starting the daemon if
//! needed), send requests, and forward daemon events to the main loop.

use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::protocol::{AGENTS_SINCE, Event, MIN_PROTOCOL, PROTOCOL, Request, read_frame, write_frame};

pub struct Client {
    stream: UnixStream,
    /// Protocol the daemon speaks.
    protocol: u32,
}

impl Client {
    /// Connect to the daemon at `socket`, starting one if nobody answers.
    /// Daemon events go to `tx` via `wrap`; `on_gone` is sent once the
    /// connection drops.
    pub fn connect_or_start<E: Send + 'static>(
        socket: &Path,
        tx: Sender<E>,
        wrap: fn(Event) -> E,
        on_gone: E,
    ) -> Result<Client> {
        Self::connect_or_start_with(socket, &std::env::current_exe()?, tx, wrap, on_gone)
    }

    /// Like `connect_or_start`, starting the daemon from the `deck` binary
    /// at `deck` (the desktop app is not that binary itself).
    pub fn connect_or_start_with<E: Send + 'static>(
        socket: &Path,
        deck: &Path,
        tx: Sender<E>,
        wrap: fn(Event) -> E,
        on_gone: E,
    ) -> Result<Client> {
        let stream = match UnixStream::connect(socket) {
            Ok(s) => s,
            Err(_) => {
                start_daemon(socket, deck)?;
                wait_for(socket)?
            }
        };
        let mut client = Client { stream, protocol: PROTOCOL };
        let mut read = client.stream.try_clone()?;
        client.send(&Request::Hello { protocol: PROTOCOL })?;
        match read_frame::<_, Event>(&mut read)? {
            Some(Event::Hello { protocol }) if (MIN_PROTOCOL..=PROTOCOL).contains(&protocol) => client.protocol = protocol,
            Some(Event::Hello { protocol }) => bail!(trf!(
                "the daemon speaks protocol {protocol} and this deck {PROTOCOL}: run `deck kill-server`",
                "el daemon habla el protocolo {protocol} y este deck el {PROTOCOL}: ejecuta `deck kill-server`"
            )),
            other => bail!(trf!("unexpected answer from the daemon: {other:?}", "respuesta inesperada del daemon: {other:?}")),
        }
        thread::spawn(move || {
            while let Ok(Some(ev)) = read_frame::<_, Event>(&mut read) {
                if tx.send(wrap(ev)).is_err() {
                    return;
                }
            }
            let _ = tx.send(on_gone);
        });
        Ok(client)
    }

    /// Does the daemon take agent states (`deck hook`)?
    pub fn has_agents(&self) -> bool {
        self.protocol >= AGENTS_SINCE
    }

    pub fn send(&mut self, req: &Request) -> Result<()> {
        write_frame(&mut self.stream, req).context("escribir al daemon")
    }
}

/// Launch `deck daemon` in its own session, detached from this terminal, so
/// closing Ghostty does not take it down. Its stderr goes to `<socket>.log`.
fn start_daemon(socket: &Path, exe: &Path) -> Result<()> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(socket.with_extension("log"))?;
    let mut cmd = Command::new(exe);
    cmd.arg("daemon")
        .env("DECK_SOCKET", socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    // SAFETY: setsid is async-signal-safe and touches no Rust state.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().context("arrancar deck daemon")?;
    Ok(())
}

fn wait_for(socket: &Path) -> Result<UnixStream> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match UnixStream::connect(socket) {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() > deadline => {
                return Err(e).with_context(|| {
                    trf!("the daemon did not start; see {}", "el daemon no arrancó; mira {}", socket.with_extension("log").display())
                });
            }
            Err(_) => thread::sleep(Duration::from_millis(30)),
        }
    }
}

/// `deck kill-server`: stop the daemon and every process it owns.
pub fn kill_server(socket: &Path) -> Result<bool> {
    let Ok(mut s) = UnixStream::connect(socket) else { return Ok(false) };
    write_frame(&mut s, &Request::Shutdown)?;
    Ok(true)
}

/// One message from `deck hook` to a running daemon: never starts one, gives
/// up fast, and stays quiet if the daemon is too old.
pub fn send_agent(socket: &Path, req: &Request) -> Result<()> {
    let stream = UnixStream::connect(socket).context(crate::i18n::tr("no daemon", "sin daemon"))?;
    let timeout = Some(std::time::Duration::from_secs(1));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let (mut w, mut r) = (stream.try_clone()?, stream);
    write_frame(&mut w, &Request::Hello { protocol: PROTOCOL })?;
    match read_frame::<_, Event>(&mut r)? {
        Some(Event::Hello { protocol }) if protocol >= AGENTS_SINCE => write_frame(&mut w, req)?,
        _ => {}
    }
    Ok(())
}
