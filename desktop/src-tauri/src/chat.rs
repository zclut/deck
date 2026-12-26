//! An agent's conversation as messages, for the chat view. It is the same
//! session as the console: claude and codex write each one to a JSONL file,
//! read here a page at a time; what the user writes goes to the console.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use deck::i18n::tr;
use deck::model::{AgentKind, Launch, Tab, TabKind};
use deck::protocol::Request;
use deck::state;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tauri::State;

use crate::{Backend, Res, err};

/// A page: read back until it has this many messages…
const PAGE_ITEMS: usize = 60;
/// …or this many bytes (these files hold much more than the messages).
const PAGE_BYTES: u64 = 24 * 1024 * 1024;
const STEP: u64 = 1024 * 1024;
/// Longest text sent of a tool's input or output.
const MAX_TOOL: usize = 6000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Agent {
    Claude,
    Codex,
}

/// What a tab's console has told so far.
#[derive(Clone, Default)]
pub struct Talk {
    /// The conversation's id, from the agent's hooks.
    pub session: Option<String>,
    /// When Deck started it (None: before Deck was opened).
    pub started: Option<SystemTime>,
}

fn agent_of(t: &Tab) -> Option<Agent> {
    match &t.kind {
        TabKind::Agent(AgentKind::Claude) => return Some(Agent::Claude),
        TabKind::Agent(AgentKind::Codex) => return Some(Agent::Codex),
        _ => {}
    }
    let Launch::Program { command, .. } = &t.launch else { return None };
    match Path::new(command).file_name()?.to_str()? {
        "claude" => Some(Agent::Claude),
        "codex" => Some(Agent::Codex),
        _ => None,
    }
}

/// The agent whose conversation this tab can show as a chat.
impl Agent {
    pub fn name(self) -> &'static str {
        if self == Agent::Claude { "claude" } else { "codex" }
    }
}

pub fn chat_agent(t: &Tab) -> Option<&'static str> {
    agent_of(t).map(Agent::name)
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Item {
    /// "user", "text", "thinking", "tool", "result" or "note".
    k: &'static str,
    /// A tool's call, shared with its result.
    #[serde(skip_serializing_if = "String::is_empty")]
    id: String,
    text: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    input: Value,
    error: bool,
}

impl Item {
    fn new(k: &'static str, text: impl Into<String>) -> Self {
        Item { k, id: String::new(), text: text.into(), input: Value::Null, error: false }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Cursor {
    file: PathBuf,
    /// Bytes [start, end) already read.
    start: u64,
    end: u64,
}

#[derive(Debug, Serialize)]
pub struct Page {
    cursor: Option<Cursor>,
    items: Vec<Item>,
    /// The items replace what was shown (another conversation).
    fresh: bool,
    #[serde(flatten)]
    seen: Seen,
}

/// What the lines read tell besides messages: the newest of each.
#[derive(Debug, Default, Serialize)]
struct Seen {
    /// The last turn started or ended here, when the file says so (codex).
    busy: Option<bool>,
    model: Option<String>,
    effort: Option<String>,
    context: Option<Context>,
}

/// How full the conversation's context is, in tokens.
#[derive(Debug, Default, PartialEq, Serialize)]
struct Context {
    used: u64,
    /// What fits, when the agent tells it.
    size: Option<u64>,
    /// What fills it (claude's /context).
    parts: Vec<(String, u64)>,
}

impl Seen {
    fn or(self, older: Seen) -> Seen {
        Seen { busy: self.busy.or(older.busy), model: self.model.or(older.model), effort: self.effort.or(older.effort), context: self.context.or(older.context) }
    }
}

// ── finding the file ─────────────────────────────────────────────────────

static FOUND: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

fn cached(session: &str, find: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = FOUND.lock().unwrap().get_or_insert_default().get(session).filter(|p| p.exists()) {
        return Some(p.clone());
    }
    let p = find()?;
    FOUND.lock().unwrap().get_or_insert_default().insert(session.to_string(), p.clone());
    Some(p)
}

/// Ids come from the agents: only plain ones may be part of a path.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn claude_file(root: &Path, session: &str) -> Option<PathBuf> {
    let name = format!("{session}.jsonl");
    std::fs::read_dir(root.join("projects")).ok()?.filter_map(Result::ok).map(|d| d.path().join(&name)).find(|p| p.is_file())
}

/// Codex's files, newest day first: sessions/2026/12/26/rollout-….jsonl.
fn codex_files(root: &Path, days: usize) -> Vec<PathBuf> {
    let sorted = |d: &Path| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).collect();
        v.sort();
        v.reverse();
        v
    };
    let days = sorted(&root.join("sessions")).into_iter().flat_map(|y| sorted(&y)).flat_map(|m| sorted(&m)).take(days);
    days.flat_map(|d| sorted(&d)).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect()
}

/// The conversation codex began in `cwd` after `since` (it only tells its
/// id when a turn ends).
pub fn codex_since(root: &Path, cwd: &Path, since: SystemTime) -> Option<PathBuf> {
    let since = since - Duration::from_secs(2);
    codex_files(root, 2).into_iter().find(|p| {
        let born = std::fs::metadata(p).and_then(|m| m.created().or_else(|_| m.modified()));
        if born.is_ok_and(|b| b < since) {
            return false;
        }
        let mut first = String::new();
        let Ok(f) = std::fs::File::open(p) else { return false };
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(f), &mut first);
        let meta: Value = serde_json::from_str(&first).unwrap_or_default();
        let there = meta["payload"]["cwd"].as_str().map(PathBuf::from);
        there.is_some_and(|c| c == cwd || c.canonicalize().ok() == cwd.canonicalize().ok())
    })
}

pub fn root(var: &str, dir: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(dir))
}

/// Is codex in the middle of a turn, by the end of its conversation?
pub fn codex_busy(file: &Path) -> Option<bool> {
    read(Agent::Codex, file, None, false).ok()?.seen.busy
}

fn locate(b: &Backend, id: &str) -> Res<Option<(Agent, PathBuf)>> {
    // Typed in a console: it is known where its files are.
    if let Some(t) = b.typed.lock().unwrap().get(id) {
        let session = t.session.as_ref().filter(|s| plain(s));
        let file = t.file.clone().or_else(|| session.and_then(|s| cached(s, || claude_file(&t.root, s))));
        return Ok(file.map(|f| (t.agent, f)));
    }
    let (projects, _) = b.load()?;
    let Some((w, t)) = projects
        .iter()
        .flat_map(|p| &p.folders)
        .flat_map(|f| &f.workspaces)
        .find_map(|w| w.tabs.iter().find(|t| t.id == id).map(|t| (w, t)))
    else {
        return Ok(None);
    };
    let Some(agent) = agent_of(t) else { return Ok(None) };
    let talk = b.talks.lock().unwrap().get(id).cloned().unwrap_or_default();
    let session = talk.session.or_else(|| t.session.clone()).filter(|s| plain(s));
    let file = match (agent, session) {
        (Agent::Claude, Some(s)) => cached(&s, || claude_file(&root("CLAUDE_CONFIG_DIR", ".claude"), &s)),
        (Agent::Claude, None) => None,
        (Agent::Codex, Some(s)) => cached(&s, || {
            let end = format!("{s}.jsonl");
            codex_files(&root("CODEX_HOME", ".codex"), usize::MAX).into_iter().find(|p| p.to_string_lossy().ends_with(&end))
        }),
        // Two of them in one folder can't be told apart yet.
        (Agent::Codex, None) if w.tabs.iter().filter(|t| agent_of(t) == Some(Agent::Codex)).count() == 1 => talk
            .started
            .and_then(|at| codex_since(&root("CODEX_HOME", ".codex"), &state::expand_home(&w.path), at)),
        (Agent::Codex, None) => None,
    };
    Ok(file.map(|f| (agent, f)))
}

// ── reading it ───────────────────────────────────────────────────────────

fn clip(s: &str) -> String {
    match s.char_indices().nth(MAX_TOOL) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// A tool's input with its long texts cut.
fn clip_input(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), clip_input(v))).collect::<Map<_, _>>()),
        Value::Array(a) => Value::Array(a.iter().take(50).map(clip_input).collect()),
        Value::String(s) => Value::String(clip(s)),
        v => v.clone(),
    }
}

/// Text of a content: a string, or blocks (images are only named).
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            // Claude also marks where each one goes in the text.
            let marked = a.iter().any(|b| b["type"] == "image");
            let part = |b: &Value| match b["type"].as_str() {
                Some("image" | "input_image") => Some(tr("[image]", "[imagen]").to_string()),
                _ if marked => b["text"].as_str().map(without_marks).filter(|t| !t.is_empty()),
                _ => b["text"].as_str().map(str::to_string),
            };
            a.iter().filter_map(part).collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

/// Without claude's "[Image #1]".
fn without_marks(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((a, b)) = rest.split_once("[Image #") {
        out.push_str(a);
        match b.split_once(']') {
            Some((n, r)) if n.bytes().all(|c| c.is_ascii_digit()) => rest = r.strip_prefix(' ').unwrap_or(r),
            _ => {
                out.push_str("[Image #");
                rest = b;
            }
        }
    }
    out.push_str(rest);
    out.trim().into()
}

/// The inside of `<tag>…</tag>` in `s`.
fn tag<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = s.split_once(&format!("<{tag}>"))?;
    Some(rest.split_once(&format!("</{tag}>")).map_or(rest, |(a, _)| a).trim())
}

/// What claude keeps as "user" text → what the user wrote, if they did.
fn claude_user(raw: &str) -> Option<Item> {
    let s = raw.trim();
    if let Some(name) = tag(s, "command-name") {
        let args = tag(s, "command-args").unwrap_or("");
        return Some(Item::new("user", format!("{name} {args}").trim()));
    }
    if let Some(c) = tag(s, "bash-input") {
        return Some(Item::new("user", format!("! {c}")));
    }
    for out in ["local-command-stdout", "bash-stdout"] {
        if let Some(o) = tag(s, out) {
            return (!o.is_empty()).then(|| Item::new("note", clip(&strip_ansi(o))));
        }
    }
    if s.starts_with("[Request interrupted") {
        return Some(Item::new("note", tr("Interrupted", "Interrumpido")));
    }
    if ["<local-command-caveat>", "<task-notification>", "<user-prompt-submit-hook>"].iter().any(|t| s.starts_with(t)) {
        return None;
    }
    // Reminders the app adds, and the marks around pasted text.
    let mut out = String::new();
    let mut rest = s;
    while let Some((a, b)) = rest.split_once("<system-reminder>") {
        out.push_str(a);
        rest = b.split_once("</system-reminder>").map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    let out: Vec<&str> = out
        .lines()
        .filter(|l| !(l.starts_with("<pasted_content") || l.starts_with("</pasted_content")) || !l.trim_end().ends_with('>'))
        .collect();
    let out = out.join("\n");
    (!out.trim().is_empty()).then(|| Item::new("user", out.trim()))
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            out.push(c);
        } else if it.peek() == Some(&'[') {
            it.next();
            while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
        }
    }
    out
}

/// "2.3k", "400k", "1M", "100" → tokens.
fn tokens(s: &str) -> Option<u64> {
    let s = s.trim().trim_start_matches('~').to_ascii_lowercase();
    let (n, by) = match s.strip_suffix('k') {
        Some(n) => (n, 1e3),
        None => s.strip_suffix('m').map_or((s.as_str(), 1.0), |n| (n, 1e6)),
    };
    n.replace(',', "").parse::<f64>().ok().map(|n| (n * by).round() as u64)
}

/// The table claude keeps of what /context shows.
fn claude_context(s: &str) -> Option<Context> {
    let s = s.trim().strip_prefix("## Context Usage")?;
    let line = s.lines().find_map(|l| l.trim().strip_prefix("**Tokens:**"))?;
    let (used, rest) = line.split_once('/')?;
    let table = s.split_once("usage by category").map_or("", |(_, t)| t);
    let table = table.split("\n#").next().unwrap_or("");
    let parts = table.lines().filter_map(|l| {
        let mut c = l.trim().trim_matches('|').split('|').map(str::trim);
        Some((c.next()?.to_string(), tokens(c.next()?)?))
    });
    Some(Context { used: tokens(used)?, size: Some(tokens(rest.split('(').next()?)?), parts: parts.collect() })
}

fn claude_line(v: &Value, out: &mut Vec<Item>, seen: &mut Seen) {
    let yes = |k: &str| v[k].as_bool() == Some(true);
    if yes("isSidechain") {
        return;
    }
    if yes("isMeta") {
        if let Some(c) = claude_context(&text_of(&v["message"]["content"])) {
            seen.context = Some(c);
        }
        return;
    }
    let human = |o: &Value| o["kind"].as_str().is_none_or(|k| k == "human");
    match v["type"].as_str() {
        Some("assistant") => {
            if let Some(m) = v["message"]["model"].as_str().filter(|m| !m.starts_with('<')) {
                seen.model = Some(m.into());
                seen.effort = v["effort"].as_str().map(str::to_string);
                let u = &v["message"]["usage"];
                let sum = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens"].iter().filter_map(|k| u[k].as_u64()).sum();
                if sum > 0 {
                    seen.context = Some(Context { used: sum, ..Context::default() });
                }
            }
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                let text = |k: &str| b[k].as_str().unwrap_or("").trim().to_string();
                match b["type"].as_str() {
                    Some("text") if !text("text").is_empty() => out.push(Item::new("text", text("text"))),
                    Some("thinking") if !text("thinking").is_empty() => out.push(Item::new("thinking", text("thinking"))),
                    Some("tool_use") => out.push(Item { id: text("id"), input: clip_input(&b["input"]), ..Item::new("tool", text("name")) }),
                    _ => {}
                }
            }
        }
        Some("user") if yes("isCompactSummary") => {
            out.push(Item::new("note", tr("Conversation summarized to free up context", "Conversación resumida para liberar contexto")))
        }
        Some("user") => {
            let c = &v["message"]["content"];
            let mut said = vec![];
            for b in c.as_array().into_iter().flatten() {
                if b["type"] == "tool_result" {
                    out.push(Item {
                        id: b["tool_use_id"].as_str().unwrap_or("").into(),
                        error: b["is_error"].as_bool() == Some(true),
                        ..Item::new("result", clip(&strip_ansi(&text_of(&b["content"]))))
                    });
                } else {
                    said.push(b.clone());
                }
            }
            let text = if c.is_string() { text_of(c) } else { text_of(&Value::Array(said)) };
            if human(&v["origin"]) {
                out.extend(claude_user(&text));
            }
        }
        // Commands and what they answer (older versions: as "user").
        Some("system") if v["subtype"] == "local_command" => {
            let text = text_of(&v["content"]);
            // /context draws its own chart: the numbers come after it.
            if !strip_ansi(&text).contains("Context usage\n") {
                out.extend(claude_user(&text));
            }
        }
        Some("system") if v["subtype"] == "compact_boundary" => {
            let used = v["compactMetadata"]["postTokens"].as_u64().unwrap_or(0);
            seen.context = Some(Context { used, ..Context::default() });
        }
        // Written while it was working.
        Some("attachment") => {
            let a = &v["attachment"];
            if a["type"] == "queued_command" && a["commandMode"].as_str().is_none_or(|m| m == "prompt") && human(&a["origin"]) {
                out.extend(claude_user(&text_of(&a["prompt"])));
            }
        }
        _ => {}
    }
}

fn codex_line(v: &Value, out: &mut Vec<Item>, seen: &mut Seen) {
    let p = &v["payload"];
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    match (v["type"].as_str(), p["type"].as_str()) {
        (Some("event_msg"), Some("task_started" | "turn_started")) => seen.busy = Some(true),
        (Some("event_msg"), Some("task_complete" | "turn_complete")) => seen.busy = Some(false),
        (Some("event_msg"), Some("turn_aborted")) => {
            seen.busy = Some(false);
            out.push(Item::new("note", tr("Interrupted", "Interrumpido")));
        }
        (Some("event_msg"), Some("token_count")) => {
            let i = &p["info"];
            if let Some(used) = i["last_token_usage"]["total_tokens"].as_u64() {
                seen.context = Some(Context { used, size: i["model_context_window"].as_u64(), parts: vec![] });
            }
        }
        (Some("turn_context"), _) => {
            let get = |k: &str| p[k].as_str().map(str::to_string);
            seen.model = get("model").or(seen.model.take());
            seen.effort = get("effort").or(seen.effort.take());
        }
        (Some("compacted"), _) => {
            out.push(Item::new("note", tr("Conversation summarized to free up context", "Conversación resumida para liberar contexto")))
        }
        (Some("response_item"), Some("message")) => {
            let mine = p["role"] == "user";
            if !mine && p["role"] != "assistant" {
                return;
            }
            // codex adds its own blocks (<environment_context>, AGENTS.md…).
            let own = |t: &str| t.trim_start().starts_with('<') || t.starts_with("# AGENTS.md");
            let blocks = p["content"].as_array().into_iter().flatten();
            let blocks = blocks.filter(|b| !(mine && b["text"].as_str().is_some_and(own))).cloned().collect();
            let text = text_of(&Value::Array(blocks));
            if !text.trim().is_empty() {
                out.push(Item::new(if mine { "user" } else { "text" }, text.trim()));
            }
        }
        (Some("response_item"), Some("reasoning")) => {
            let text = text_of(&p["summary"]);
            if !text.trim().is_empty() {
                out.push(Item::new("thinking", text));
            }
        }
        (Some("response_item"), Some("function_call")) => {
            let args = serde_json::from_str(&s("arguments")).unwrap_or_else(|_| json!({ "input": s("arguments") }));
            out.push(Item { id: s("call_id"), input: clip_input(&args), ..Item::new("tool", s("name")) });
        }
        (Some("response_item"), Some("custom_tool_call")) => {
            out.push(Item { id: s("call_id"), input: json!({ "input": clip(&s("input")) }), ..Item::new("tool", s("name")) });
        }
        (Some("response_item"), Some("local_shell_call")) => {
            out.push(Item { id: s("call_id"), input: clip_input(&p["action"]), ..Item::new("tool", "shell") });
        }
        (Some("response_item"), Some("web_search_call")) => {
            out.push(Item { input: clip_input(&p["action"]), ..Item::new("tool", "web_search") });
        }
        (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
            let o = &p["output"];
            // Some versions wrap it: {"output": "…", "metadata": {…}}.
            let inner = o.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).filter(|v| v["output"].is_string());
            let text = inner.as_ref().map_or_else(|| text_of(o), |v| text_of(&v["output"]));
            let error = inner.is_some_and(|v| v["metadata"]["exit_code"].as_i64().is_some_and(|c| c != 0));
            out.push(Item { id: s("call_id"), error, ..Item::new("result", clip(&strip_ansi(&text))) });
        }
        _ => {}
    }
}

fn parse(agent: Agent, bytes: &[u8]) -> (Vec<Item>, Seen) {
    let (mut out, mut seen) = (vec![], Seen::default());
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else { continue };
        match agent {
            Agent::Claude => claude_line(&v, &mut out, &mut seen),
            Agent::Codex => codex_line(&v, &mut out, &mut seen),
        }
    }
    (out, seen)
}

fn bytes(f: &mut std::fs::File, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0; (to - from) as usize];
    f.seek(SeekFrom::Start(from))?;
    f.read_exact(&mut buf)?;
    Ok(buf)
}

/// The last page of whole lines before `end`.
fn page_before(agent: Agent, path: &Path, end: u64) -> std::io::Result<Page> {
    let mut f = std::fs::File::open(path)?;
    let (mut start, mut last) = (end, None);
    let (mut items, mut seen): (Vec<Item>, _) = (vec![], Seen::default());
    // The start of a line whose beginning is in the page before.
    let mut half: Vec<u8> = vec![];
    loop {
        let from = start.saturating_sub(STEP);
        let mut buf = bytes(&mut f, from, start)?;
        buf.extend_from_slice(&half);
        start = from;
        // What follows the last line is still being written.
        if last.is_none()
            && let Some(i) = buf.iter().rposition(|b| *b == b'\n')
        {
            buf.truncate(i + 1);
            last = Some(start + i as u64 + 1);
        }
        let head = if start == 0 { 0 } else { buf.iter().position(|b| *b == b'\n').map_or(buf.len(), |i| i + 1) };
        if last.is_some() {
            let (mut new, older) = parse(agent, &buf[head..]);
            new.append(&mut items);
            items = new;
            seen = seen.or(older);
        }
        half = buf[..head].to_vec();
        if start == 0 || (last.is_some() && (items.len() >= PAGE_ITEMS || end - start >= PAGE_BYTES)) {
            let at = start + head as u64;
            let cursor = Cursor { file: path.into(), start: at, end: last.unwrap_or(0).max(at) };
            return Ok(Page { cursor: Some(cursor), items, fresh: false, seen });
        }
    }
}

/// What was written after `c`.
fn page_after(agent: Agent, c: &Cursor, len: u64) -> std::io::Result<Page> {
    let mut f = std::fs::File::open(&c.file)?;
    let buf = bytes(&mut f, c.end, len)?;
    let tail = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let (items, seen) = parse(agent, &buf[..tail]);
    Ok(Page { cursor: Some(Cursor { end: c.end + tail as u64, ..c.clone() }), items, fresh: false, seen })
}

fn read(agent: Agent, file: &Path, cursor: Option<Cursor>, earlier: bool) -> std::io::Result<Page> {
    let len = std::fs::metadata(file)?.len();
    match cursor.filter(|c| c.file == file && c.end <= len) {
        Some(c) if earlier => {
            let mut p = page_before(agent, file, c.start)?;
            if let Some(n) = &mut p.cursor {
                n.end = c.end;
            }
            p.seen = Seen::default();
            Ok(p)
        }
        Some(c) => page_after(agent, &c, len),
        None => Ok(Page { fresh: true, ..page_before(agent, file, len)? }),
    }
}

// ── commands ─────────────────────────────────────────────────────────────

/// The conversation of tab `id`: its last page, what is new after `cursor`
/// or, with `earlier`, the page before it.
#[tauri::command]
pub async fn chat_read(b: State<'_, Backend>, id: String, cursor: Option<Cursor>, earlier: bool) -> Res<Page> {
    let Some((agent, file)) = locate(&b, &id)? else {
        return Ok(Page { cursor: None, items: vec![], fresh: cursor.is_some(), seen: Seen::default() });
    };
    tauri::async_runtime::spawn_blocking(move || read(agent, &file, cursor, earlier)).await.map_err(err)?.map_err(err)
}

/// A file's size when it was read, and the title in it.
type Title = (u64, Option<String>);
static TITLES: Mutex<Option<HashMap<PathBuf, Title>>> = Mutex::new(None);
/// Claude writes the title again every few turns: no need to go further back.
const TITLE_BACK: u64 = 16 * STEP;

/// The newest title in claude's file; one set by the user wins.
fn claude_title(path: &Path) -> std::io::Result<Option<String>> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let (mut end, mut half) = (len, vec![]);
    while end > 0 && len - end < TITLE_BACK {
        let from = end.saturating_sub(STEP);
        let mut buf = bytes(&mut f, from, end)?;
        buf.extend_from_slice(&half);
        end = from;
        let head = if end == 0 { 0 } else { buf.iter().position(|b| *b == b'\n').map_or(buf.len(), |i| i + 1) };
        let mut found = [None, None];
        for l in buf[head..].split(|b| *b == b'\n') {
            // Only these short lines are worth parsing.
            if l.len() > 4096 || !l.windows(7).any(|w| w == b"-title\"") {
                continue;
            }
            let v: Value = serde_json::from_slice(l).unwrap_or_default();
            for (i, (kind, key)) in [("custom-title", "customTitle"), ("ai-title", "aiTitle")].into_iter().enumerate() {
                if v["type"] == kind {
                    found[i] = v[key].as_str().map(str::to_string).filter(|t| !t.trim().is_empty());
                }
            }
        }
        let [custom, ai] = found;
        if let Some(t) = custom.or(ai) {
            return Ok(Some(t));
        }
        half = buf[..head].to_vec();
    }
    Ok(None)
}

/// Codex keeps every conversation's name in one index; the last one counts.
fn codex_title(index: &str, id: &str) -> Option<String> {
    let line = index.lines().rev().find(|l| l.contains(id))?;
    let v: Value = serde_json::from_str(line).ok()?;
    v["thread_name"].as_str().filter(|t| !t.trim().is_empty()).map(str::to_string)
}

fn title_of(agent: Agent, file: &Path) -> Option<String> {
    if agent == Agent::Codex {
        let name = file.file_stem()?.to_str()?;
        let id = name.get(name.len().checked_sub(36)?..)?;
        return codex_title(&std::fs::read_to_string(root("CODEX_HOME", ".codex").join("session_index.jsonl")).ok()?, id);
    }
    let len = std::fs::metadata(file).ok()?.len();
    if let Some((at, t)) = TITLES.lock().unwrap().get_or_insert_default().get(file)
        && *at == len
    {
        return t.clone();
    }
    let t = claude_title(file).ok()?;
    TITLES.lock().unwrap().get_or_insert_default().insert(file.into(), (len, t.clone()));
    t
}

/// What each agent's conversation is called, by tab.
#[tauri::command]
pub async fn chat_titles(b: State<'_, Backend>) -> Res<HashMap<String, String>> {
    let (projects, _) = b.load()?;
    let tabs = projects.iter().flat_map(|p| &p.folders).flat_map(|f| &f.workspaces).flat_map(|w| &w.tabs);
    let typed = b.typed.lock().unwrap().clone();
    let ids: Vec<String> = tabs.filter(|t| agent_of(t).is_some() || typed.contains_key(&t.id)).map(|t| t.id.clone()).collect();
    let mut files = vec![];
    for id in ids {
        if let Some((agent, file)) = locate(&b, &id)? {
            files.push((id, agent, file));
        }
    }
    let read = move || files.into_iter().filter_map(|(id, agent, file)| Some((id, title_of(agent, &file)?))).collect();
    tauri::async_runtime::spawn_blocking(read).await.map_err(err)
}

/// The model new sessions of `agent` start with, if the user set one.
#[tauri::command]
pub fn chat_default_model(agent: Option<String>) -> Option<String> {
    if agent.as_deref() != Some("claude") {
        return None;
    }
    let text = std::fs::read_to_string(root("CLAUDE_CONFIG_DIR", ".claude").join("settings.json")).ok()?;
    serde_json::from_str::<Value>(&text).ok()?["model"].as_str().map(str::to_string)
}

/// What to type in the console for a message: commands as typed (so the
/// agent offers them), the rest as a paste, which keeps its lines.
fn typed(text: &str) -> String {
    let text: String = text.trim().chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
    if text.starts_with('/') && !text.contains('\n') { text } else { format!("\x1b[200~{text}\x1b[201~") }
}

/// Send a message to the agent in tab `id`, with the images in these files.
#[tauri::command]
pub async fn chat_send(b: State<'_, Backend>, id: String, text: String, images: Option<Vec<String>>) -> Res<()> {
    if !b.sessions.lock().unwrap().get(&id).is_some_and(Option::is_none) {
        return Err(tr("the agent isn't running", "el agente no está en marcha").into());
    }
    // Out of it, the message would run in the shell under it.
    if b.typed.lock().unwrap().contains_key(&id) && !crate::typed::alive(&b, &id) {
        return Err(tr("the agent isn't running", "el agente no está en marcha").into());
    }
    // Each path in a paste of its own is an image for them.
    for path in images.unwrap_or_default() {
        b.send(&Request::Input { id: id.clone(), data: format!("\x1b[200~{path}\x1b[201~").into_bytes() })?;
        let _ = tauri::async_runtime::spawn_blocking(|| std::thread::sleep(Duration::from_millis(400))).await;
    }
    let data = if text.trim().is_empty() { String::new() } else { typed(&text) };
    // Enter in the same breath would count as part of the paste.
    let wait = 200 + (data.len() as u64 / 40).min(1000);
    b.send(&Request::Input { id: id.clone(), data: data.into_bytes() })?;
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(Duration::from_millis(wait))).await;
    b.send(&Request::Input { id, data: b"\r".to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(items: &[Item]) -> Vec<(&str, &str)> {
        items.iter().map(|i| (i.k, i.text.as_str())).collect()
    }

    #[test]
    fn images_in_messages() {
        let img = serde_json::json!({"type":"image","source":{}});
        let name = tr("[image]", "[imagen]");
        let of = |t: &str| text_of(&serde_json::json!([{"type":"text","text":t}, img]));
        assert_eq!(of("[Image #1] what is this?"), format!("what is this?\n{name}"));
        assert_eq!(of("[Image #12]"), name);
        assert_eq!(of("see [Image #x] here"), format!("see [Image #x] here\n{name}"));
        assert_eq!(text_of(&serde_json::json!([{"type":"text","text":"[Image #1] typed"}])), "[Image #1] typed");
    }

    #[test]
    fn claude_messages() {
        let lines = [
            r#"{"type":"mode","mode":"x"}"#,
            r#"{"type":"user","origin":{"kind":"human"},"message":{"content":"hi\n<system-reminder>no</system-reminder>"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"hidden"}}"#,
            r#"{"type":"user","origin":{"kind":"task-notification"},"message":{"content":"hidden"}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"hidden"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"**ok**"}]}}"#,
            r#"{"type":"assistant","effort":"high","message":{"model":"claude-x","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"\u001b[31mbad\u001b[0m"}]}]}}"#,
            r#"{"type":"user","message":{"content":"<command-message>c</command-message><command-name>/model</command-name><command-args>opus</command-args>"}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"and this"}}"#,
            r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#,
            "half a li",
        ];
        let (items, seen) = parse(Agent::Claude, lines.join("\n").as_bytes());
        assert_eq!(
            kinds(&items),
            [("user", "hi"), ("text", "**ok**"), ("tool", "Bash"), ("result", "bad"), ("user", "/model opus"), ("user", "and this"), ("note", tr("Interrupted", "Interrumpido"))]
        );
        assert_eq!((items[2].id.as_str(), items[3].id.as_str(), items[3].error), ("t1", "t1", true));
        assert_eq!(items[2].input["command"], "ls");
        assert_eq!((seen.model.as_deref(), seen.effort.as_deref()), (Some("claude-x"), Some("high")));
    }

    #[test]
    fn claude_context_and_commands() {
        let table = "## Context Usage\n\n**Model:** m  \n**Tokens:** 2.3k / 400k (1%)\n\n### Estimated usage by category\n\n| Category | Tokens | Percentage |\n|---|---|---|\n| System prompt | 100 | 0.0% |\n| Free space | 364.7k | 91.2% |\n\n### Skills\n\n| Skill | Source | Tokens |\n|---|---|---|\n| x | y | ~480 |\n";
        let turn = json!({"type":"assistant","message":{"model":"m","usage":{"input_tokens":5,"cache_read_input_tokens":90,"output_tokens":5},"content":[]}});
        let shown = json!({"type":"system","subtype":"local_command","content":"<local-command-stdout> \u{1b}[1mContext usage\u{1b}[22m\nxx</local-command-stdout>"});
        let set = json!({"type":"system","subtype":"local_command","content":"<local-command-stdout>Set model to X</local-command-stdout>"});
        let meta = json!({"type":"user","isMeta":true,"message":{"content":table}});
        let (items, seen) = parse(Agent::Claude, format!("{turn}\n{shown}\n{set}").as_bytes());
        assert_eq!(kinds(&items), [("note", "Set model to X")]);
        assert_eq!(seen.context, Some(Context { used: 100, ..Context::default() }));
        let (_, seen) = parse(Agent::Claude, format!("{turn}\n{meta}").as_bytes());
        let parts = vec![("System prompt".to_string(), 100), ("Free space".to_string(), 364_700)];
        assert_eq!(seen.context, Some(Context { used: 2300, size: Some(400_000), parts }));
        let codex = json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":7},"model_context_window":258400}}});
        assert_eq!(parse(Agent::Codex, codex.to_string().as_bytes()).1.context, Some(Context { used: 7, size: Some(258_400), parts: vec![] }));
    }

    #[test]
    fn titles() {
        let f = std::env::temp_dir().join(format!("deck-title-{}.jsonl", std::process::id()));
        let ai = |t: &str| format!("{}\n", json!({"type":"ai-title","aiTitle":t}));
        // The title is a few steps back, before long lines.
        let pad = format!("{}\n", json!({"type":"user","x":"y".repeat(700_000)})).repeat(4);
        std::fs::write(&f, format!("{}{}{pad}", ai("Old"), ai("New"))).unwrap();
        assert_eq!(claude_title(&f).unwrap().as_deref(), Some("New"));
        std::fs::write(&f, format!("{}\n{}", json!({"type":"custom-title","customTitle":"Mine"}), ai("New"))).unwrap();
        assert_eq!(claude_title(&f).unwrap().as_deref(), Some("Mine"));
        std::fs::write(&f, "{}\n").unwrap();
        assert_eq!(claude_title(&f).unwrap(), None);
        std::fs::remove_file(&f).unwrap();
        let index = "{\"id\":\"a\",\"thread_name\":\"One\"}\n{\"id\":\"b\",\"thread_name\":\"Two\"}\n{\"id\":\"a\",\"thread_name\":\"One, again\"}\n";
        assert_eq!(codex_title(index, "a").as_deref(), Some("One, again"));
        assert_eq!(codex_title(index, "c"), None);
    }

    #[test]
    fn codex_messages() {
        let lines = [
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"hidden"}]}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>x"}]}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"fix it"}]}}"#,
            r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"c","arguments":"{\"command\":[\"ls\"]}"}}"#,
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c","output":"{\"output\":\"a.txt\",\"metadata\":{\"exit_code\":1}}"}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]}}"#,
        ];
        let (items, seen) = parse(Agent::Codex, lines.join("\n").as_bytes());
        assert_eq!(kinds(&items), [("user", "fix it"), ("tool", "shell"), ("result", "a.txt"), ("text", "done")]);
        assert_eq!((items[1].input["command"][0].as_str(), items[2].error, seen.busy), (Some("ls"), true, Some(true)));
    }

    #[test]
    fn pages_join_without_gaps() {
        let f = std::env::temp_dir().join(format!("deck-chat-{}.jsonl", std::process::id()));
        // Longer than a step each, so lines are cut by the reads.
        let line = |i: usize| format!("{}\n", json!({"type":"user","message":{"content":format!("m{i}")},"pad":"x".repeat(30_000)}));
        let all: String = (0..200).map(line).collect();
        std::fs::write(&f, format!("{all}{{\"type\":\"us")).unwrap();
        let mut p = read(Agent::Claude, &f, None, false).unwrap();
        assert!(p.fresh);
        let mut seen: Vec<String> = p.items.iter().map(|i| i.text.clone()).collect();
        assert_eq!(seen.last().unwrap(), "m199");
        while p.cursor.as_ref().unwrap().start > 0 {
            p = read(Agent::Claude, &f, p.cursor, true).unwrap();
            seen.splice(0..0, p.items.iter().map(|i| i.text.clone()));
        }
        assert_eq!(seen, (0..200).map(|i| format!("m{i}")).collect::<Vec<_>>());
        // The line being written, once it is whole.
        std::fs::write(&f, format!("{all}{}", line(200))).unwrap();
        let p = read(Agent::Claude, &f, p.cursor, false).unwrap();
        assert_eq!((kinds(&p.items), p.fresh), (vec![("user", "m200")], false));
        std::fs::write(&f, line(7)).unwrap();
        assert!(read(Agent::Claude, &f, p.cursor, false).unwrap().fresh, "a shorter file is another one");
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn messages_are_pasted_and_commands_typed() {
        assert_eq!(typed(" /model "), "/model");
        assert_eq!(typed("a\nb"), "\x1b[200~a\nb\x1b[201~");
        assert_eq!(typed("a\x1b[201~\rrm"), "\x1b[200~a[201~rm\x1b[201~", "can't end the paste itself");
        assert!(plain("019b-ab") && !plain("../x") && !plain(""));
    }

    /// Counts the messages of a real file: DECK_CHAT_FILE=… cargo test -- --ignored real_file --nocapture
    #[test]
    #[ignore]
    fn real_file() {
        let f = PathBuf::from(std::env::var_os("DECK_CHAT_FILE").unwrap());
        let agent = if f.to_string_lossy().contains(".codex") { Agent::Codex } else { Agent::Claude };
        let at = std::time::Instant::now();
        let p = read(agent, &f, None, false).unwrap();
        let mut n = std::collections::BTreeMap::new();
        for i in &p.items {
            *n.entry(i.k).or_insert(0) += 1;
        }
        let odd = p.items.iter().filter(|i| i.k == "user" && i.text.starts_with('<')).count();
        let c = p.cursor.unwrap();
        println!("{:?} title={:?}", p.seen, title_of(agent, &f).map(|t| t.chars().count()));
        println!("{n:?} odd={odd} read={}KB of {}KB in {:?}", (c.end - c.start) / 1024, c.end / 1024, at.elapsed());
    }
}
