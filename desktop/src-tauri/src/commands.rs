//! Saved commands (the `[[command]]` entries of config.toml and a repo's
//! `.deck.toml`, the same ones the terminal app runs with `c`).

use std::path::PathBuf;

use deck::config::{self, Origin};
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

/// The saved commands visible in the workspace at `path`.
#[tauri::command]
pub fn commands_list(b: State<Backend>, path: PathBuf) -> Res<Value> {
    let (cfg, _) = config::load(&b.config_dir);
    let (project, repo) = owner(&b, &path)?;
    let (list, warning) = config::commands_for(&cfg, &project, &repo);
    let items: Vec<Value> = list
        .iter()
        .map(|c| {
            let origin = match c.origin {
                Origin::Global => "global",
                Origin::Project => "project",
                Origin::Repo => "repo",
            };
            json!({ "name": c.name, "run": c.run, "origin": origin })
        })
        .collect();
    Ok(json!({ "commands": items, "warning": warning }))
}

/// Save a new command in config.toml (for every project).
#[tauri::command]
pub fn command_add(b: State<Backend>, name: String, run: String) -> Res<()> {
    let (name, run) = (name.trim(), run.trim());
    if name.is_empty() || run.is_empty() {
        return Err(tr("the name and the command can't be empty", "el nombre y el comando no pueden estar vacíos").into());
    }
    // They are run by name.
    let (cfg, _) = config::load(&b.config_dir);
    if cfg.commands.iter().any(|c| c.project.is_none() && c.name == name) {
        return Err(tr("there is already a command with that name", "ya hay un comando con ese nombre").into());
    }
    config::append_command(&b.config_dir, name, run).map(|_| ()).map_err(err)
}

/// Run a saved command in a new tab of the workspace at `path`.
#[tauri::command]
pub fn command_tab(b: State<Backend>, path: PathBuf, name: String) -> Res<String> {
    let (cfg, _) = config::load(&b.config_dir);
    let (project, repo) = owner(&b, &path)?;
    let (list, _) = config::commands_for(&cfg, &project, &repo);
    let c = list.iter().find(|c| c.name == name).ok_or(tr("unknown command", "comando desconocido"))?;
    let launch: Launch = c.launch();
    push_tab(&b, &path, &c.name, TabKind::Command, launch)
}
