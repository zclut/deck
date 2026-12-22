//! The models an agent CLI can use, for the bot editor's menu (see
//! `deck::models`). Claude's list comes from the network: kept an hour.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use deck::models::{self, List};

use crate::{Res, err};

static CLAUDE: Mutex<Option<(Instant, List)>> = Mutex::new(None);

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// `agent` is the agent's program name (claude, codex…).
#[tauri::command]
pub async fn agent_models(agent: String) -> Res<Vec<(String, String)>> {
    let Some(home) = home() else { return Ok(vec![]) };
    if agent != "claude" {
        return models::agent_models(&agent, &home);
    }
    if let Some((at, list)) = CLAUDE.lock().unwrap().as_ref()
        && at.elapsed() < Duration::from_secs(3600)
    {
        return Ok(list.clone());
    }
    let list = tauri::async_runtime::spawn_blocking(move || models::agent_models("claude", &home)).await.map_err(err)??;
    *CLAUDE.lock().unwrap() = Some((Instant::now(), list.clone()));
    Ok(list)
}
