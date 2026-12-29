//! Files open in vim: ask before closing one with unsaved changes, and
//! offer what a vim that died left in its swap file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use deck::i18n::tr;
use deck::model::{TabKind, Workspace};
use deck::protocol::Request;
use deck::{state, swap, trash, trf};
use serde::Serialize;
use tauri::State;

use crate::{Backend, Res, err, kill_tab};

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Full path of the file open in tab `id` (None: not an editor).
fn file_of(b: &Backend, id: &str) -> Res<Option<PathBuf>> {
    let (projects, _) = b.load()?;
    let find = |w: &Workspace| {
        w.tabs.iter().find(|t| t.id == id).and_then(|t| match &t.kind {
            TabKind::Editor { file } => Some(state::expand_home(&w.path).join(file)),
            _ => None,
        })
    };
    Ok(projects.iter().flat_map(|p| &p.folders).flat_map(|f| &f.workspaces).find_map(find))
}

fn running(b: &Backend, id: &str) -> bool {
    b.sessions.lock().unwrap().get(id).is_some_and(Option::is_none)
}

fn unsaved(b: &Backend, id: &str) -> Res<Option<(PathBuf, swap::Swap)>> {
    if !running(b, id) {
        return Ok(None);
    }
    Ok(file_of(b, id)?.and_then(|f| swap::unsaved(&f, &b.config_dir, home().as_deref()).map(|s| (f, s))))
}

fn name(f: &Path) -> String {
    f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Names of the files with unsaved changes among the tabs `ids`.
#[tauri::command]
pub async fn editor_unsaved(b: State<'_, Backend>, ids: Vec<String>) -> Res<Vec<(String, String)>> {
    let mut out = vec![];
    for id in ids {
        if let Some((f, _)) = unsaved(&b, &id)? {
            out.push((id, name(&f)));
        }
    }
    Ok(out)
}

/// Save in vim. An error (and the tab stays) if it could not: vim shows why.
#[tauri::command]
pub async fn editor_save(b: State<'_, Backend>, id: String) -> Res<()> {
    save(&b, id).await
}

async fn save(b: &Backend, id: String) -> Res<()> {
    b.send(&Request::Input { id: id.clone(), data: b"\x1b\x1b:wa\r".to_vec() })?;
    for _ in 0..30 {
        pause(100).await;
        if unsaved(b, &id)?.is_none() {
            return Ok(());
        }
    }
    let f = file_of(b, &id)?.map(|f| name(&f)).unwrap_or_default();
    Err(trf!("{f} could not be saved: look at what vim says", "no se pudo guardar {f}: mira lo que dice vim"))
}

/// Stop vim without saving; its swap file (with the changes) goes to the Trash.
#[tauri::command]
pub async fn editor_discard(b: State<'_, Backend>, id: String) -> Res<()> {
    discard(&b, id, &trash::trash_dir().map_err(err)?).await
}

async fn discard(b: &Backend, id: String, bin: &Path) -> Res<()> {
    let Some((_, s)) = unsaved(b, &id)? else { return Ok(()) };
    kill_tab(b, &id)?;
    for _ in 0..30 {
        if !swap::alive(&s) {
            break;
        }
        pause(100).await;
    }
    // Still there: it is offered the next time the file is opened.
    if !swap::alive(&s) && s.path.exists() {
        trash::move_to(bin, &s.path).map_err(err)?;
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Left {
    file: String,
    /// The file was written after those changes.
    newer: bool,
}

/// Unsaved changes of tab `id`'s file left by a vim that died.
#[tauri::command]
pub async fn editor_left(b: State<'_, Backend>, id: String) -> Res<Option<Left>> {
    if running(&b, &id) {
        return Ok(None);
    }
    let Some(f) = file_of(&b, &id)? else { return Ok(None) };
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    Ok(swap::left(&f, &b.config_dir, home().as_deref()).map(|s| Left { file: name(&f), newer: time(&f) > time(&s.path) }))
}

/// Start tab `id` with the changes its last vim left, or move them to the
/// Trash (`keep` false; then the tab is started as usual).
#[tauri::command]
pub async fn editor_recover(b: State<'_, Backend>, id: String, keep: bool, rows: u16, cols: u16) -> Res<()> {
    recover(&b, id, keep, rows, cols)
}

fn recover(b: &Backend, id: String, keep: bool, rows: u16, cols: u16) -> Res<()> {
    let gone = || tr("those changes are not there any more", "esos cambios ya no están").to_string();
    let f = file_of(b, &id)?.ok_or_else(gone)?;
    let s = swap::left(&f, &b.config_dir, home().as_deref()).ok_or_else(gone)?;
    if !keep {
        return trash::move_to(&trash::trash_dir().map_err(err)?, &s.path).map(|_| ()).map_err(err);
    }
    let dir = b.config_dir.join("recovered");
    std::fs::create_dir_all(&dir).map_err(err)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let kept = dir.join(format!("{}.{stamp}.swp", name(&f)));
    crate::start_with(b, id, rows, cols, |t| {
        let TabKind::Editor { file } = &t.kind else { return Err(gone()) };
        t.launch = swap::recover(&t.launch, file, &s.path, &kept)
            .ok_or(tr("this editor can't recover them", "este editor no puede recuperarlos"))?;
        Ok(())
    })
}

async fn pause(ms: u64) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(Duration::from_millis(ms))).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use deck::client::Client;
    use deck::model::{Project, Tab};

    /// Real vim in a real daemon, all in a scratch folder.
    #[test]
    fn vim_saves_discards_and_recovers() {
        if !Path::new("/usr/bin/vim").exists() {
            return;
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("deck-ed-{}-{stamp}", std::process::id()));
        let (ws, cfg, bin) = (root.join("ws"), root.join("cfg"), root.join("bin"));
        for d in [&ws, &cfg, &bin] {
            std::fs::create_dir_all(d).unwrap();
        }
        let file = ws.join("it's a.txt");
        std::fs::write(&file, "one\n").unwrap();
        let socket = root.join("d.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || deck::daemon::serve(listener));
        let (tx, rx) = std::sync::mpsc::channel();
        let client = Client::connect_or_start_with(&socket, Path::new("/none"), tx, Some, None).unwrap();
        // Read what vim draws, so it never blocks.
        std::thread::spawn(move || while rx.recv().is_ok() {});

        let rc = deck::vimrc::for_editor("vim", &cfg, Some(&root)).unwrap().unwrap();
        let rel = PathBuf::from("it's a.txt");
        let mut w = state::new_workspace(&ws, deck::model::WorkspaceKind::Main);
        w.tabs = vec![Tab {
            id: "t".into(),
            name: "a".into(),
            kind: TabKind::Editor { file: rel.clone() },
            launch: deck::app::editor_launch("/usr/bin/vim", Some(&rc), &rel, None),
            status: deck::model::TabStatus::NotStarted,
            activity: deck::model::Activity::Idle,
            unseen: false,
            last_output: None,
            session: None,
            resumed: false,
        }];
        let mut f = state::new_folder(&ws).unwrap();
        f.workspaces = vec![w];
        let mut projects: Vec<Project> = state::bootstrap(&ws).unwrap();
        projects.truncate(1);
        projects[0].folders = vec![f];
        let b = Backend {
            client: std::sync::Mutex::new(Some(client)),
            socket,
            deck: "/none".into(),
            config_dir: cfg.clone(),
            claude_settings: None,
            sessions: Default::default(),
            agents: Default::default(),
            talks: Default::default(),
            typed: Default::default(),
            asleep: Default::default(),
            typed_at: Default::default(),
            seen: Default::default(),
            nudge: Default::default(),
        };
        b.save(&projects, 0).unwrap();

        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            for _ in 0..80 {
                if ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("timed out: {what}");
        };
        let swaps = || swap::of(&file, &cfg, None);
        let kind = |s: &str| b.send(&Request::Input { id: "t".into(), data: s.as_bytes().to_vec() }).unwrap();
        let dirty = || unsaved(&b, "t").unwrap().is_some();
        let text = || std::fs::read_to_string(&file).unwrap();
        let start = || {
            crate::start(&b, "t".into(), 24, 80).unwrap();
            wait("vim opens", &|| !swaps().is_empty());
            // What is typed while it starts is lost, and it may be slow.
            std::thread::sleep(Duration::from_millis(1500));
        };

        start();
        assert!(swaps()[0].path.starts_with(&cfg), "no swap file in the project");
        assert!(!dirty());
        kind("iA ");
        wait("typed", &dirty);
        // Save, straight from insert mode.
        tauri::async_runtime::block_on(save(&b, "t".into())).unwrap();
        assert_eq!(text(), "A one\n");
        kill_tab(&b, "t").unwrap();
        wait("closed", &|| swaps().is_empty());

        // Don't save: the file stays, the changes go to the Trash.
        start();
        kind("iB ");
        wait("typed", &dirty);
        tauri::async_runtime::block_on(discard(&b, "t".into(), &bin)).unwrap();
        assert!(swaps().is_empty());
        assert_eq!((text().as_str(), std::fs::read_dir(&bin).unwrap().count()), ("A one\n", 1));

        // Killed with unsaved changes: they come back.
        start();
        kind("iC ");
        wait("typed", &dirty);
        kill_tab(&b, "t").unwrap();
        wait("left", &|| swap::left(&file, &cfg, None).is_some());
        recover(&b, "t".into(), true, 24, 80).unwrap();
        wait("recovered", &dirty);
        assert!(swap::left(&file, &cfg, None).is_none(), "not offered twice");
        tauri::async_runtime::block_on(save(&b, "t".into())).unwrap();
        assert_eq!(text(), "C A one\n");
        assert_eq!(std::fs::read_dir(cfg.join("recovered")).unwrap().count(), 1);
        kill_tab(&b, "t").unwrap();
        wait("closed", &|| swaps().is_empty());

        // By itself, switched with vim open.
        start();
        kind("iD ");
        wait("typed", &dirty);
        std::thread::sleep(Duration::from_millis(1600));
        assert_eq!(text(), "C A one\n", "off: only when asked");
        deck::vimrc::write_options(&cfg, true, None, &[]).unwrap();
        kind("E ");
        wait("saved while typing", &|| text() == "D E C A one\n" && !dirty());
        // Something else wrote the file: never over it.
        std::fs::write(&file, "from outside\n").unwrap();
        kind("F ");
        std::thread::sleep(Duration::from_millis(1800));
        assert_eq!(text(), "from outside\n");
        assert!(dirty());
        kill_tab(&b, "t").unwrap();
        wait("closed", &|| !swaps().iter().any(swap::alive));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
