//! Adding projects and folders from the desktop app.

use std::path::{Path, PathBuf};
use std::process::Command;

use deck::config;
use deck::i18n::tr;
use deck::model::Project;
use deck::state;
use deck::trf;
use serde::Deserialize;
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
    projects.push(Project { name, folders: vec![folder], selected: 0, collapsed: false, icon: None, color: None, group: None });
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
    let p = projects.get_mut(index).ok_or(tr("project not found", "proyecto no encontrado"))?;
    let old = std::mem::replace(&mut p.name, name.to_string());
    // Its commands name it.
    let mine = config::Scope::Project(old.clone());
    if !projects.iter().any(|p| p.name == old) && config::load(&b.config_dir).0.commands.iter().any(|c| c.scope() == mine) {
        let to = config::Scope::Project(name.to_string());
        config::change_commands(&b.config_dir, |c| if c.scope() == mine { config::Change::Move(to.clone()) } else { config::Change::Keep })
            .map_err(err)?;
    }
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

/// A project in the order wanted: where it is now, its name, its group.
#[derive(Debug, Deserialize)]
pub struct Place {
    index: usize,
    name: String,
    group: Option<String>,
}

/// Put every project in this order and in these groups.
#[tauri::command]
pub fn projects_arrange(b: State<Backend>, places: Vec<Place>) -> Res<()> {
    let (projects, active) = b.load()?;
    // The list may have changed while it was dragged.
    let (projects, active) =
        arrange(projects, active, places).ok_or(tr("the projects have changed: try again", "los proyectos han cambiado: prueba otra vez"))?;
    b.save(&projects, active)
}

fn arrange(projects: Vec<Project>, active: usize, places: Vec<Place>) -> Option<(Vec<Project>, usize)> {
    if places.len() != projects.len() {
        return None;
    }
    let mut old: Vec<Option<Project>> = projects.into_iter().map(Some).collect();
    let now = places.iter().position(|p| p.index == active)?;
    let mut out = vec![];
    for p in places {
        let mut project = old.get_mut(p.index)?.take().filter(|x| x.name == p.name)?;
        project.group = p.group.map(|g| g.trim().to_string()).filter(|g| !g.is_empty());
        out.push(project);
    }
    Some((out, now))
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
    fn arranging() {
        let all = || ["a", "b", "c"].map(|n| Project { name: n.into(), folders: vec![], selected: 0, collapsed: false, icon: None, color: None, group: None }).to_vec();
        let at = |l: &[(usize, &str, &str)]| l.iter().map(|(i, n, g)| Place { index: *i, name: n.to_string(), group: Some(g.to_string()) }).collect();
        let (l, active) = arrange(all(), 0, at(&[(2, "c", " "), (0, "a", "Work"), (1, "b", "Work")])).unwrap();
        assert_eq!(l.iter().map(|p| (p.name.as_str(), p.group.as_deref())).collect::<Vec<_>>(), [("c", None), ("a", Some("Work")), ("b", Some("Work"))]);
        assert_eq!(active, 1);
        // One missing, twice the same, or another one there now.
        assert!(arrange(all(), 0, at(&[(0, "a", "")])).is_none());
        assert!(arrange(all(), 0, at(&[(0, "a", ""), (0, "a", ""), (1, "b", "")])).is_none());
        assert!(arrange(all(), 0, at(&[(0, "a", ""), (2, "b", ""), (1, "c", "")])).is_none());
    }
}
