//! Tab templates: the shell plus the agent CLIs found in `$PATH`.
//! Milestone 4 adds templates from `config.toml`.

use std::path::Path;

use crate::model::{AgentKind, Launch, TabKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub label: String,
    pub kind: TabKind,
    pub launch: Launch,
}

/// Agent CLIs deck knows about: (binary, kind).
const KNOWN: &[(&str, Option<AgentKind>)] = &[
    ("claude", Some(AgentKind::Claude)),
    ("codex", Some(AgentKind::Codex)),
    ("gemini", Some(AgentKind::Gemini)),
    ("opencode", None),
    ("aider", None),
    ("cursor-agent", None),
    ("amp", None),
    ("goose", None),
];

/// Templates available given a `$PATH` value; `is_exe` decides whether a
/// candidate file is an executable (injected for tests).
pub fn templates_from(path_var: &str, is_exe: impl Fn(&Path) -> bool) -> Vec<Template> {
    let mut out = vec![Template { label: "shell".into(), kind: TabKind::Shell, launch: Launch::Shell }];
    for (bin, kind) in KNOWN {
        let found = std::env::split_paths(path_var)
            .filter(|dir| !dir.as_os_str().is_empty())
            .any(|dir| is_exe(&dir.join(bin)));
        if found {
            out.push(Template {
                label: (*bin).into(),
                kind: TabKind::Agent(kind.clone().unwrap_or_else(|| AgentKind::Other((*bin).into()))),
                launch: Launch::Program { command: (*bin).into(), args: vec![] },
            });
        }
    }
    out
}

pub fn templates() -> Vec<Template> {
    let path = std::env::var("PATH").unwrap_or_default();
    templates_from(&path, is_executable)
}

/// Is `bin` an executable somewhere on `$PATH`?
pub fn installed(bin: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&path).filter(|d| !d.as_os_str().is_empty()).any(|d| is_executable(&d.join(bin)))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_always_first_then_found_agents_in_known_order() {
        let t = templates_from("/a:/b", |p| {
            matches!(p.to_str(), Some("/b/codex") | Some("/a/claude") | Some("/a/aider"))
        });
        let labels: Vec<_> = t.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["shell", "claude", "codex", "aider"]);
        assert_eq!(t[1].kind, TabKind::Agent(AgentKind::Claude));
        assert_eq!(t[3].kind, TabKind::Agent(AgentKind::Other("aider".into())));
        assert_eq!(t[2].launch, Launch::Program { command: "codex".into(), args: vec![] });
    }

    #[test]
    fn empty_path_gives_only_shell() {
        assert_eq!(templates_from("", |_| true).len(), 1);
    }
}
