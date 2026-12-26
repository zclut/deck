//! Agent state from the agents themselves. claude runs `deck hook claude`
//! on its hook events (configured with `--settings`, never in the user's
//! own settings files); codex runs `deck hook codex <json>` when a turn
//! ends (its `notify` option). The hook tells the daemon, which tells deck.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::Value;

use crate::git::shell_quote;
use crate::model::{AgentKind, Launch, Tab, TabKind, Workspace};
use crate::protocol::{AgentState, Request, SpawnSpec};

/// Environment of every tab: which tab it is and where the daemon listens.
pub const TAB_ENV: &str = "DECK_TAB";
pub const SOCKET_ENV: &str = "DECK_SOCKET";

/// Process for a tab, started in its workspace (or here, if the workspace
/// path does not exist). Also says whether it resumes a conversation.
pub fn spawn_spec(ws: &Workspace, tab: &Tab, socket: &Path, claude_settings: Option<&Path>, deck: &Path) -> (SpawnSpec, bool) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let ws_path = crate::state::expand_home(&ws.path);
    let cwd = if ws_path.is_dir() {
        ws_path
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
    };
    let (before, after, resumed) = agent_args(tab, claude_settings, deck);
    let (command, args, mut env) = match tab.launch.clone() {
        Launch::Shell => (shell, vec!["-l".into()], vec![]),
        Launch::Program { command, args } => (command, before.into_iter().chain(args).chain(after).collect(), vec![]),
        Launch::ShellCommand { line, env } => (shell, vec!["-lc".into(), line], env),
    };
    env.push((TAB_ENV.into(), tab.id.clone()));
    env.push((SOCKET_ENV.into(), socket.to_string_lossy().into_owned()));
    (SpawnSpec { command, args, cwd, env }, resumed)
}

/// File deck writes for `claude --settings`.
pub const CLAUDE_SETTINGS: &str = "claude-hooks.json";

/// claude hook events deck listens to.
const CLAUDE_EVENTS: &[&str] = &["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PermissionRequest", "Notification", "Stop"];

/// The `--settings` file: one `deck hook claude` per event.
pub fn claude_settings(deck: &Path) -> String {
    let command = format!("{} hook claude", shell_quote(&deck.to_string_lossy()));
    let hook = serde_json::json!([{ "matcher": "*", "hooks": [{ "type": "command", "command": command, "timeout": 5 }] }]);
    let hooks: serde_json::Map<String, Value> = CLAUDE_EVENTS.iter().map(|e| (e.to_string(), hook.clone())).collect();
    serde_json::to_string_pretty(&serde_json::json!({ "hooks": hooks })).unwrap_or_default()
}

/// Write the settings file (if it changed); returns its path.
pub fn write_claude_settings(config_dir: &Path, deck: &Path) -> Result<PathBuf> {
    let path = config_dir.join(CLAUDE_SETTINGS);
    let text = claude_settings(deck);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        std::fs::create_dir_all(config_dir)?;
        std::fs::write(&path, text)?;
    }
    Ok(path)
}

/// A claude hook's stdin → the state to report (None: nothing to say).
pub fn parse_claude(input: &str) -> Option<(AgentState, Option<String>)> {
    let v: Value = serde_json::from_str(input).ok()?;
    let session = v.get("session_id").and_then(Value::as_str).map(str::to_string);
    let state = match v.get("hook_event_name").and_then(Value::as_str)? {
        "SessionStart" => AgentState::Idle,
        // At once: the notification of a permission comes seconds later.
        "PermissionRequest" => AgentState::Waiting,
        // These two ask the user something.
        "PreToolUse" if matches!(v.get("tool_name").and_then(Value::as_str), Some("AskUserQuestion" | "ExitPlanMode")) => AgentState::Waiting,
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => AgentState::Working,
        "Stop" => AgentState::Done,
        "Notification" => {
            // "Claude is waiting for your input" comes a while after it
            // finished: still done, not a new question.
            let msg = v.get("message").and_then(Value::as_str).unwrap_or("");
            if msg.contains("waiting for your input") {
                return None;
            }
            AgentState::Waiting
        }
        _ => return None,
    };
    Some((state, session))
}

/// codex `notify` payload → the state to report.
pub fn parse_codex(arg: &str) -> Option<(AgentState, Option<String>)> {
    let v: Value = serde_json::from_str(arg).ok()?;
    match v.get("type").and_then(Value::as_str)? {
        "agent-turn-complete" => {
            let session = ["thread-id", "thread_id", "session_id"]
                .iter()
                .find_map(|k| v.get(*k).and_then(Value::as_str))
                .map(str::to_string);
            Some((AgentState::Done, session))
        }
        _ => None,
    }
}

/// `deck hook <agent> [payload]`: report and exit quietly, whatever happens.
pub fn run(args: &[String]) {
    let Some(tab) = std::env::var_os(TAB_ENV).map(|t| t.to_string_lossy().into_owned()) else { return };
    let parsed = match args.first().map(String::as_str) {
        Some("claude") => {
            let mut input = String::new();
            let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
            parse_claude(&input)
        }
        Some("codex") => args.last().and_then(|a| parse_codex(a)),
        _ => None,
    };
    let Some((state, session)) = parsed else { return };
    let Ok(socket) = crate::protocol::socket_path() else { return };
    let _ = crate::client::send_agent(&socket, &Request::Agent { id: tab, state, session });
}

/// Extra arguments for an agent tab: claude gets the hooks file and, with a
/// known session, `--resume`; codex gets `notify`. Returns them and whether
/// the start resumes a conversation.
pub fn agent_args(tab: &Tab, claude_settings: Option<&Path>, deck: &Path) -> (Vec<String>, Vec<String>, bool) {
    let Launch::Program { command, .. } = &tab.launch else { return (vec![], vec![], false) };
    let bin = Path::new(command).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let agent = match &tab.kind {
        TabKind::Agent(k) => Some(k),
        _ => None,
    };
    match (bin.as_str(), agent) {
        ("claude", _) | (_, Some(AgentKind::Claude)) => {
            let mut after = vec![];
            if let Some(s) = claude_settings {
                after.extend(["--settings".to_string(), s.to_string_lossy().into_owned()]);
            }
            let resume = tab.session.is_some();
            if let Some(id) = &tab.session {
                after.extend(["--resume".to_string(), id.clone()]);
            }
            (vec![], after, resume)
        }
        ("codex", _) | (_, Some(AgentKind::Codex)) => {
            let deck = deck.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
            (vec!["-c".into(), format!(r#"notify=["{deck}","hook","codex"]"#)], vec![], false)
        }
        _ => (vec![], vec![], false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Activity, TabStatus};

    fn tab(kind: TabKind, command: &str, session: Option<&str>) -> Tab {
        Tab {
            id: "t".into(),
            name: "x".into(),
            kind,
            launch: Launch::Program { command: command.into(), args: vec![] },
            status: TabStatus::NotStarted,
            activity: Activity::Idle,
            unseen: false,
            last_output: None,
            session: session.map(str::to_string),
            resumed: false,
        }
    }

    #[test]
    fn claude_events_map_to_states() {
        let ev = |name: &str, extra: &str| format!(r#"{{"session_id":"abc","hook_event_name":"{name}"{extra}}}"#);
        assert_eq!(parse_claude(&ev("SessionStart", "")), Some((AgentState::Idle, Some("abc".into()))));
        assert_eq!(parse_claude(&ev("UserPromptSubmit", r#","prompt":"hola""#)).unwrap().0, AgentState::Working);
        assert_eq!(parse_claude(&ev("PreToolUse", "")).unwrap().0, AgentState::Working);
        assert_eq!(parse_claude(&ev("PreToolUse", r#","tool_name":"AskUserQuestion""#)).unwrap().0, AgentState::Waiting);
        assert_eq!(parse_claude(&ev("PermissionRequest", r#","tool_name":"Bash""#)).unwrap().0, AgentState::Waiting);
        assert_eq!(parse_claude(&ev("Stop", "")).unwrap().0, AgentState::Done);
        let perm = ev("Notification", r#","message":"Claude needs your permission to use Bash""#);
        assert_eq!(parse_claude(&perm).unwrap().0, AgentState::Waiting);
        let idle = ev("Notification", r#","message":"Claude is waiting for your input""#);
        assert_eq!(parse_claude(&idle), None);
        assert_eq!(parse_claude(&ev("SubagentStop", "")), None);
        assert_eq!(parse_claude("no json"), None);
    }

    #[test]
    fn codex_notify() {
        let done = r#"{"type":"agent-turn-complete","thread-id":"th1","last-assistant-message":"listo"}"#;
        assert_eq!(parse_codex(done), Some((AgentState::Done, Some("th1".into()))));
        assert_eq!(parse_codex(r#"{"type":"otra"}"#), None);
    }

    #[test]
    fn settings_file_runs_deck_hook() {
        let s = claude_settings(Path::new("/opt/my deck/deck"));
        let v: Value = serde_json::from_str(&s).unwrap();
        for e in CLAUDE_EVENTS {
            let cmd = &v["hooks"][e][0]["hooks"][0]["command"];
            assert_eq!(cmd, "'/opt/my deck/deck' hook claude", "{e}");
        }
    }

    #[test]
    fn launch_arguments() {
        let deck = Path::new("/bin/deck");
        let settings = Path::new("/c/claude-hooks.json");
        let claude = tab(TabKind::Agent(AgentKind::Claude), "claude", None);
        assert_eq!(agent_args(&claude, Some(settings), deck), (vec![], vec!["--settings".into(), "/c/claude-hooks.json".into()], false));
        let back = tab(TabKind::Agent(AgentKind::Claude), "/usr/local/bin/claude", Some("abc"));
        let (_, after, resumed) = agent_args(&back, Some(settings), deck);
        assert_eq!((after[2].as_str(), after[3].as_str(), resumed), ("--resume", "abc", true));
        let codex = tab(TabKind::Agent(AgentKind::Codex), "codex", None);
        assert_eq!(agent_args(&codex, None, deck).0, ["-c", r#"notify=["/bin/deck","hook","codex"]"#]);
        assert_eq!(agent_args(&tab(TabKind::Shell, "bash", None), Some(settings), deck), (vec![], vec![], false));
    }
}
