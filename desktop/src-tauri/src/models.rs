//! The models an agent CLI can use, for the bot editor's menu: Claude's
//! from the Models API (with Claude Code's own login), Codex's from the
//! list Codex keeps in ~/.codex/models_cache.json. Others: none (the page
//! keeps its own list).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use deck::usage;
use serde_json::Value;

use crate::{Res, err};

type List = Vec<(String, String)>;
static CLAUDE: Mutex<Option<(Instant, List)>> = Mutex::new(None);

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Codex's cached list: the models it shows (`visibility: "list"`), in its order.
pub fn codex_models(home: &Path) -> List {
    let Ok(text) = std::fs::read_to_string(home.join(".codex/models_cache.json")) else { return vec![] };
    parse_codex(&text)
}

fn parse_codex(text: &str) -> List {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let mut list: Vec<(i64, String, String)> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"].as_str().is_none_or(|s| s == "list"))
        .filter_map(|m| {
            let slug = m["slug"].as_str()?;
            let name = m["display_name"].as_str().unwrap_or(slug);
            Some((m["priority"].as_i64().unwrap_or(i64::MAX), slug.to_string(), name.to_string()))
        })
        .collect();
    list.sort_by_key(|m| m.0);
    list.into_iter().map(|(_, s, n)| (s, n)).collect()
}

/// `agent` is the agent's program name (claude, codex…).
#[tauri::command]
pub async fn agent_models(agent: String) -> Res<Vec<(String, String)>> {
    let Some(home) = home() else { return Ok(vec![]) };
    match agent.as_str() {
        "claude" => {
            if let Some((at, list)) = CLAUDE.lock().unwrap().as_ref()
                && at.elapsed() < Duration::from_secs(3600)
            {
                return Ok(list.clone());
            }
            let list = tauri::async_runtime::spawn_blocking(move || usage::claude_models(&home)).await.map_err(err)??;
            *CLAUDE.lock().unwrap() = Some((Instant::now(), list.clone()));
            Ok(list)
        }
        "codex" => Ok(codex_models(&home)),
        _ => Ok(vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_cache() {
        let t = r#"{"models":[
            {"slug":"b","display_name":"B","visibility":"list","priority":4},
            {"slug":"hidden","visibility":"hide","priority":1},
            {"slug":"a","display_name":"A","visibility":"list","priority":2}]}"#;
        assert_eq!(parse_codex(t), [("a".into(), "A".into()), ("b".into(), "B".into())]);
        assert!(parse_codex("{}").is_empty());
    }
}
