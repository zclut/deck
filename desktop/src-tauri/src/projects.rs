//! Adding projects and folders from the desktop app.

use std::path::{Path, PathBuf};
use std::process::Command;

use deck::model::Project;
use deck::state;
use tauri::State;

use crate::{Backend, Res, err};

/// Ask for a folder with macOS's own picker. `None` when cancelled.
#[tauri::command]
pub async fn pick_folder(prompt: String) -> Res<Option<String>> {
    let script = format!(
        "POSIX path of (choose folder with prompt {})",
        serde_json::to_string(&prompt).map_err(err)?
    );
    let out = Command::new("/usr/bin/osascript").args(["-e", &script]).output().map_err(err)?;
    if !out.status.success() {
        return Ok(None); // the user cancelled
    }
    let p = String::from_utf8_lossy(&out.stdout).trim().trim_end_matches('/').to_string();
    Ok((!p.is_empty()).then_some(p))
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// A new project holding the folder at `path`, named after it.
#[tauri::command]
pub fn project_add(b: State<Backend>, path: PathBuf, name: Option<String>) -> Res<String> {
    let folder = state::new_folder(&path).map_err(err)?;
    let (mut projects, _) = b.load()?;
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| name_of(&folder.repo_path));
    let ws = folder.workspaces[0].path.display().to_string();
    projects.push(Project { name, folders: vec![folder], selected: 0, collapsed: false });
    let active = projects.len() - 1;
    b.save(&projects, active)?;
    Ok(ws)
}

/// Add the folder at `path` to the project at index `project`.
#[tauri::command]
pub fn folder_add(b: State<Backend>, project: usize, path: PathBuf) -> Res<String> {
    let folder = state::new_folder(&path).map_err(err)?;
    let (mut projects, active) = b.load()?;
    let p = projects.get_mut(project).ok_or("project not found")?;
    if p.folders.iter().any(|f| f.repo_path == folder.repo_path) {
        return Err("esa carpeta ya está en el proyecto".into());
    }
    let ws = folder.workspaces[0].path.display().to_string();
    p.folders.push(folder);
    p.collapsed = false;
    b.save(&projects, active)?;
    Ok(ws)
}
