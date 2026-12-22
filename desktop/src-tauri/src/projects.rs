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

/// New worktree workspace on `branch` for the folder whose repo is `repo`.
/// An existing branch is checked out; a new one starts at `base`.
/// Returns the new workspace's path.
#[tauri::command]
pub async fn workspace_create(b: State<'_, Backend>, repo: PathBuf, branch: String, base: String) -> Res<String> {
    let branch = branch.trim().to_string();
    if branch.is_empty() {
        return Err("pon el nombre de la rama".into());
    }
    let base = if base.trim().is_empty() { "HEAD".to_string() } else { base.trim().to_string() };
    let (r, br, bs) = (repo.clone(), branch.clone(), base.clone());
    let path = tauri::async_runtime::spawn_blocking(move || deck::git::add_worktree(&r, &br, &bs))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))?;
    let ws = state::new_workspace(&path, deck::model::WorkspaceKind::Worktree { branch, base });
    let (mut projects, _) = b.load()?;
    let mut at = None;
    for (pi, p) in projects.iter_mut().enumerate() {
        if let Some(f) = p.folders.iter_mut().find(|f| f.repo_path == repo) {
            f.workspaces.push(ws);
            p.collapsed = false;
            at = Some(pi);
            break;
        }
    }
    let active = at.ok_or("folder not found")?;
    b.save(&projects, active)?;
    Ok(path.display().to_string())
}
