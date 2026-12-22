//! The models an agent CLI can use, for the bot editor's menu: Claude's
//! from the Models API (with Claude Code's own login), Codex's from the
//! list Codex keeps in ~/.codex/models_cache.json. Others: none (the page
//! keeps its own list).

use std::path::Path;

use serde_json::Value;

use crate::usage;

/// (id, display name) pairs.
pub type List = Vec<(String, String)>;

/// The models of `agent` (its program name: claude, codex…); `home` is the
/// user's home directory. Claude's come from the network: no cache here.
pub fn agent_models(agent: &str, home: &Path) -> Result<List, String> {
    match agent {
        "claude" => usage::claude_models(home),
        "codex" => Ok(codex_models(home)),
        _ => Ok(vec![]),
    }
}

/// Codex's cached list: the models it shows (`visibility: "list"`), in its order.
pub fn codex_models(home: &Path) -> List {
    let Ok(text) = std::fs::read_to_string(home.join(".codex/models_cache.json")) else { return vec![] };
    parse_codex(&text)
}

pub fn parse_codex(text: &str) -> List {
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
        assert!(agent_models("gemini", Path::new("/nonexistent")).unwrap().is_empty());
    }
}
