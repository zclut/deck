//! Saved commands (the `[[command]]` entries of config.toml and a repo's
//! `.deck.toml`, the same ones the terminal app runs with `c`).

use std::path::PathBuf;

use deck::config::{self, Change, Origin, Scope};
use deck::i18n::tr;
use deck::model::{Launch, TabKind};
use serde_json::{Value, json};
use tauri::State;

use crate::{Backend, Res, err, push_tab};

/// The project holding the workspace at `path`, and its repo.
fn owner(b: &Backend, path: &PathBuf) -> Res<(String, PathBuf)> {
    let (projects, _) = b.load()?;
    for p in &projects {
        for f in &p.folders {
            if f.workspaces.iter().any(|w| &w.path == path) {
                return Ok((p.name.clone(), f.repo_path.clone()));
            }
        }
    }
    Err(tr("workspace not found", "workspace no encontrado").into())
}

fn origin_str(o: Origin) -> &'static str {
    match o {
        Origin::Global => "global",
        Origin::Project => "project",
        Origin::Folder => "folder",
        Origin::Repo => "repo",
    }
}

/// The saved commands visible in the workspace at `path`.
#[tauri::command]
pub fn commands_list(b: State<Backend>, path: PathBuf) -> Res<Value> {
    let (cfg, _) = config::load(&b.config_dir);
    let (project, repo) = owner(&b, &path)?;
    let (list, warning) = config::commands_for(&cfg, &project, &repo);
    let items: Vec<Value> = list
        .iter()
        .map(|c| {
            json!({ "name": c.name, "run": c.run, "origin": origin_str(c.origin) })
        })
        .collect();
    Ok(json!({ "commands": items, "warning": warning }))
}

/// "folder", "project" or "global", for the workspace at `path`.
fn scope_of(b: &Backend, path: &PathBuf, scope: &str) -> Res<Scope> {
    let (project, repo) = owner(b, path)?;
    match scope {
        "folder" => Ok(Scope::Folder(repo)),
        "project" => Ok(Scope::Project(project)),
        "global" => Ok(Scope::All),
        _ => Err(tr("that command is in the repo's .deck.toml", "ese comando está en el .deck.toml del repo").into()),
    }
}

/// They are told apart by name, in each place.
fn free(b: &Backend, name: &str, scope: &Scope) -> Res<()> {
    let (cfg, _) = config::load(&b.config_dir);
    if cfg.commands.iter().any(|c| c.name == name && c.scope() == *scope) {
        return Err(tr("there is already a command with that name", "ya hay un comando con ese nombre").into());
    }
    Ok(())
}

/// Save a new command in config.toml, for a folder, a project or all.
#[tauri::command]
pub fn command_add(b: State<Backend>, path: PathBuf, name: String, run: String, scope: String) -> Res<()> {
    let (name, run) = (name.trim(), run.trim());
    if name.is_empty() || run.is_empty() {
        return Err(tr("the name and the command can't be empty", "el nombre y el comando no pueden estar vacíos").into());
    }
    let scope = scope_of(&b, &path, &scope)?;
    free(&b, name, &scope)?;
    config::append_command(&b.config_dir, name, run, &scope).map(|_| ()).map_err(err)
}

/// Change where the command `name` of `origin` applies, or remove it (no `to`).
#[tauri::command]
pub fn command_change(b: State<Backend>, path: PathBuf, name: String, origin: String, to: Option<String>) -> Res<()> {
    let from = scope_of(&b, &path, &origin)?;
    let to = to.map(|t| scope_of(&b, &path, &t)).transpose()?;
    if let Some(to) = &to {
        free(&b, &name, to)?;
    }
    config::change_commands(&b.config_dir, |c| match &to {
        _ if c.name != name || c.scope() != from => Change::Keep,
        Some(to) => Change::Move(to.clone()),
        None => Change::Remove,
    })
    .map_err(err)
}

/// Run a saved command in a new tab of the workspace at `path`.
#[tauri::command]
pub fn command_tab(b: State<Backend>, path: PathBuf, name: String, origin: String) -> Res<String> {
    let (cfg, _) = config::load(&b.config_dir);
    let (project, repo) = owner(&b, &path)?;
    let (list, _) = config::commands_for(&cfg, &project, &repo);
    let c = list.iter().find(|c| c.name == name && origin_str(c.origin) == origin).ok_or(tr("unknown command", "comando desconocido"))?;
    let launch: Launch = c.launch();
    push_tab(&b, &path, &c.name, TabKind::Command, launch)
}
