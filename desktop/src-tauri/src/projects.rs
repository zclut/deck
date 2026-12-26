//! Adding projects and folders from the desktop app.

use std::path::{Path, PathBuf};
use std::process::Command;

use deck::i18n::tr;
use deck::model::Project;
use deck::state;
use deck::trf;
use serde_json::Value;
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
    projects.push(Project { name, folders: vec![folder], selected: 0, collapsed: false, icon: None, color: None });
    let active = projects.len() - 1;
    b.save(&projects, active)?;
    Ok(ws)
}

/// Add the folder at `path` to the project at index `project`.
#[tauri::command]
pub fn folder_add(b: State<Backend>, project: usize, path: PathBuf) -> Res<String> {
    let folder = state::new_folder(&path).map_err(err)?;
    let (mut projects, active) = b.load()?;
    let p = projects.get_mut(project).ok_or(tr("project not found", "proyecto no encontrado"))?;
    if p.folders.iter().any(|f| f.repo_path == folder.repo_path) {
        return Err(tr("that folder is already in the project", "esa carpeta ya está en el proyecto").into());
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
        return Err(tr("enter the branch name", "pon el nombre de la rama").into());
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
    let active = at.ok_or(tr("folder not found", "carpeta no encontrada"))?;
    b.save(&projects, active)?;
    Ok(path.display().to_string())
}

/// Rename project `index` (only its name in deck).
#[tauri::command]
pub fn project_rename(b: State<Backend>, index: usize, name: String) -> Res<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(tr("the name can't be empty", "el nombre no puede estar vacío").into());
    }
    let (mut projects, active) = b.load()?;
    projects.get_mut(index).ok_or(tr("project not found", "proyecto no encontrado"))?.name = name.to_string();
    b.save(&projects, active)
}

/// Project `index`'s icon (a name of the page's set, or an emoji) and color
/// ("#rrggbb"). None: without it.
#[tauri::command]
pub fn project_style(b: State<Backend>, index: usize, icon: Option<String>, color: Option<String>) -> Res<()> {
    let icon = icon.map(|i| i.trim().to_string()).filter(|i| !i.is_empty());
    // The longest emoji (a family) is 7 characters; a name, a few more.
    if icon.as_ref().is_some_and(|i| i.chars().count() > 16) {
        return Err(tr("the icon must be a single emoji", "el icono tiene que ser un solo emoji").into());
    }
    if color.as_ref().is_some_and(|c| !is_color(c)) {
        return Err(tr("invalid color", "color no válido").into());
    }
    let (mut projects, active) = b.load()?;
    let p = projects.get_mut(index).ok_or(tr("project not found", "proyecto no encontrado"))?;
    p.icon = icon;
    p.color = color;
    b.save(&projects, active)
}

fn is_color(c: &str) -> bool {
    c.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Forget project `index` and stop its consoles. Nothing on disk changes.
#[tauri::command]
pub fn project_remove(b: State<Backend>, index: usize) -> Res<()> {
    let (mut projects, active) = b.load()?;
    if index >= projects.len() {
        return Err(tr("project not found", "proyecto no encontrado").into());
    }
    if projects.len() == 1 {
        return Err(tr("it's the only project: create another before removing it", "es el único proyecto: crea otro antes de quitarlo").into());
    }
    let gone = projects.remove(index);
    for t in gone.folders.iter().flat_map(|f| &f.workspaces).flat_map(|w| &w.tabs) {
        crate::kill_tab(&b, &t.id)?;
    }
    let active = if active > index { active - 1 } else { active.min(projects.len() - 1) };
    b.save(&projects, active)
}

/// Move the project at `index` (called `name`) to position `to`.
#[tauri::command]
pub fn project_move(b: State<Backend>, index: usize, name: String, to: usize) -> Res<()> {
    let (mut projects, active) = b.load()?;
    // The list may have changed while it was dragged.
    if projects.get(index).is_none_or(|p| p.name != name) {
        return Err(tr("project not found", "proyecto no encontrado").into());
    }
    let active = move_item(&mut projects, index, to, active);
    b.save(&projects, active)
}

/// Move `list[from]` to `to`; returns where `active` ends up.
fn move_item<T>(list: &mut Vec<T>, from: usize, to: usize, active: usize) -> usize {
    let item = list.remove(from);
    let to = to.min(list.len());
    list.insert(to, item);
    if active == from {
        return to;
    }
    let active = if active > from { active - 1 } else { active };
    if active >= to { active + 1 } else { active }
}

/// Rename folder `folder` of project `project` (only its name in deck).
#[tauri::command]
pub fn folder_rename(b: State<Backend>, project: usize, folder: usize, name: String) -> Res<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(tr("the name can't be empty", "el nombre no puede estar vacío").into());
    }
    let (mut projects, active) = b.load()?;
    let f = projects.get_mut(project).and_then(|p| p.folders.get_mut(folder)).ok_or(tr("folder not found", "carpeta no encontrada"))?;
    f.name = name.to_string();
    b.save(&projects, active)
}

/// Take folder `folder` out of project `project` and stop its consoles.
/// The folder and its worktrees stay on disk.
#[tauri::command]
pub fn folder_remove(b: State<Backend>, project: usize, folder: usize) -> Res<()> {
    let (mut projects, active) = b.load()?;
    let p = projects.get_mut(project).ok_or(tr("project not found", "proyecto no encontrado"))?;
    if folder >= p.folders.len() {
        return Err(tr("folder not found", "carpeta no encontrada").into());
    }
    if p.folders.len() == 1 {
        return Err(tr("it's the project's only folder: remove the whole project", "es la única carpeta del proyecto: quita el proyecto entero").into());
    }
    let gone = p.folders.remove(folder);
    p.selected = 0;
    for t in gone.workspaces.iter().flat_map(|w| &w.tabs) {
        crate::kill_tab(&b, &t.id)?;
    }
    b.save(&projects, active)
}

/// Before deleting the worktree at `path`: its branch, whether it is gone
/// from disk, and its uncommitted changes (deck never deletes those).
#[tauri::command]
pub async fn workspace_check(path: PathBuf) -> Res<Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let missing = !path.exists();
        let changes = if missing { vec![] } else { deck::git::changes(&path).map_err(|e| format!("{e:#}"))? };
        Ok(serde_json::json!({ "missing": missing, "changes": changes.len(), "first": changes.first().map(|c| c.get(3..).unwrap_or(c).to_string()) }))
    })
    .await
    .map_err(err)?
}

/// Delete the worktree at `path` of `repo` (refused if it has uncommitted
/// changes), and its branch too if asked and merged (`git branch -d`).
/// Its consoles stop and it leaves the sidebar. Returns what was done.
#[tauri::command]
pub async fn workspace_delete(b: State<'_, Backend>, repo: PathBuf, path: PathBuf, branch: Option<String>) -> Res<String> {
    let (r, p) = (repo.clone(), path.clone());
    let msg = tauri::async_runtime::spawn_blocking(move || -> Res<String> {
        deck::git::remove_worktree(&r, &p).map_err(|e| format!("{e:#}"))?;
        Ok(match branch {
            Some(b) => match deck::git::delete_branch(&r, &b) {
                Ok(()) => trf!("workspace and branch {b} deleted", "workspace y rama {b} borrados"),
                Err(e) => trf!("workspace deleted; branch {b} stays: {e:#}", "workspace borrado; la rama {b} se queda: {e:#}"),
            },
            None => tr("workspace deleted", "workspace borrado").to_string(),
        })
    })
    .await
    .map_err(err)??;
    let (mut projects, active) = b.load()?;
    for f in projects.iter_mut().flat_map(|p| &mut p.folders) {
        if let Some(i) = f.workspaces.iter().position(|w| w.path == path) {
            let ws = f.workspaces.remove(i);
            for t in &ws.tabs {
                crate::kill_tab(&b, &t.id)?;
            }
        }
    }
    b.save(&projects, active)?;
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_keeps_the_active_one() {
        for from in 0..4 {
            for to in 0..5 {
                for active in 0..4 {
                    let mut l = vec!['a', 'b', 'c', 'd'];
                    let (moved, shown) = (l[from], l[active]);
                    let now = move_item(&mut l, from, to, active);
                    assert_eq!((l[to.min(3)], l[now], l.len()), (moved, shown, 4));
                }
            }
        }
    }
}
