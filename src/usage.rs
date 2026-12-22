//! How much of their plan limits Claude Code and Codex have used, per limit
//! window (5 hours, a week, a month on some plans), with when each resets.
//!
//! Same sources the agents themselves use. Claude: its OAuth token (macOS
//! Keychain item "Claude Code-credentials", or ~/.claude/.credentials.json)
//! against api.anthropic.com/api/oauth/usage. Codex: ~/.codex/auth.json
//! against chatgpt.com/backend-api/wham/usage. Each token only goes to the
//! service that issued it, through `curl` with the header on stdin (never
//! in argv, where `ps` would show it). Tokens are never stored or logged.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Claude,
    Codex,
}

/// One limit window.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// Its length: "5h", "7d", "30d".
    pub label: String,
    /// 0–100.
    pub used: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub provider: Provider,
    /// Shortest window first.
    pub windows: Vec<Window>,
    pub error: Option<String>,
}

impl Usage {
    fn failed(provider: Provider, error: String) -> Usage {
        Usage { provider, windows: vec![], error: Some(error) }
    }

    /// The window closest to its limit.
    pub fn tightest(&self) -> Option<&Window> {
        self.windows.iter().max_by(|a, b| a.used.total_cmp(&b.used))
    }
}

/// "5h", "7d", "30d" for a window of that many seconds.
fn label(seconds: i64) -> String {
    if seconds < 86400 { format!("{}h", (seconds + 1800) / 3600) } else { format!("{}d", (seconds + 43200) / 86400) }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Usage of every provider signed in on this machine (none: empty).
pub fn fetch_all(home: &Path) -> Vec<Usage> {
    let mut out = Vec::new();
    if let Some(token) = claude_token(home) {
        out.push(match token {
            Ok(t) => fetch_claude(&t),
            Err(e) => Usage::failed(Provider::Claude, e),
        });
    }
    if let Some(auth) = codex_auth(home) {
        out.push(fetch_codex(&auth));
    }
    out
}

// ── Claude ───────────────────────────────────────────────────────────────

/// None: not signed in. Err: signed in but the token can't be used.
fn claude_token(home: &Path) -> Option<Result<String, String>> {
    let raw = keychain("Claude Code-credentials").or_else(|| std::fs::read_to_string(home.join(".claude/.credentials.json")).ok())?;
    Some(claude_token_from(&raw, now()))
}

fn claude_token_from(raw: &str, now: i64) -> Result<String, String> {
    let v: Value = serde_json::from_str(raw.trim()).map_err(|_| "unreadable Claude credentials".to_string())?;
    let oauth = &v["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().ok_or_else(|| "no Claude login".to_string())?;
    // expiresAt is in milliseconds.
    if let Some(exp) = oauth["expiresAt"].as_i64()
        && exp / 1000 < now
    {
        return Err(crate::i18n::tr("login expired: open claude to renew it", "sesión caducada: abre claude para renovarla").into());
    }
    Ok(token.to_string())
}

fn keychain(service: &str) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = Command::new("security").args(["find-generic-password", "-s", service, "-w"]).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn fetch_claude(token: &str) -> Usage {
    let headers = [format!("Authorization: Bearer {token}"), "anthropic-beta: oauth-2025-04-20".into()];
    match get("https://api.anthropic.com/api/oauth/usage", &headers) {
        Ok(body) => parse_claude(&body),
        Err(e) => Usage::failed(Provider::Claude, e),
    }
}

/// The Claude models the signed-in account can use, newest first, as
/// (id, display name), from the Models API with Claude Code's own login.
pub fn claude_models(home: &Path) -> Result<Vec<(String, String)>, String> {
    let token = claude_token(home).ok_or_else(|| "no Claude login".to_string())??;
    let headers = [
        format!("Authorization: Bearer {token}"),
        "anthropic-beta: oauth-2025-04-20".into(),
        "anthropic-version: 2023-06-01".into(),
    ];
    get("https://api.anthropic.com/v1/models?limit=100", &headers).map(|b| parse_models(&b))
}

pub fn parse_models(body: &str) -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    v["data"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|m| {
                    let id = m["id"].as_str()?;
                    Some((id.to_string(), m["display_name"].as_str().unwrap_or(id).to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_claude(body: &str) -> Usage {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return Usage::failed(Provider::Claude, "unexpected answer".into());
    };
    let window = |w: &Value, label: &str| -> Option<Window> {
        let used = w["utilization"].as_f64().or_else(|| w["used_percentage"].as_f64())?;
        Some(Window { label: label.into(), used: used.clamp(0.0, 100.0), resets_at: time(&w["resets_at"]) })
    };
    let windows = [window(&v["five_hour"], "5h"), window(&v["seven_day"], "7d")].into_iter().flatten().collect();
    Usage { provider: Provider::Claude, windows, error: None }
}

// ── Codex ────────────────────────────────────────────────────────────────

struct CodexAuth {
    token: String,
    account: Option<String>,
}

fn codex_auth(home: &Path) -> Option<CodexAuth> {
    let dir = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".codex"));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("auth.json")).ok()?).ok()?;
    let tokens = &v["tokens"];
    Some(CodexAuth {
        token: tokens["access_token"].as_str()?.to_string(),
        account: tokens["account_id"].as_str().map(str::to_string),
    })
}

fn fetch_codex(auth: &CodexAuth) -> Usage {
    let mut headers = vec![format!("Authorization: Bearer {}", auth.token), "OpenAI-Beta: codex-1".into()];
    if let Some(a) = &auth.account {
        headers.push(format!("ChatGPT-Account-Id: {a}"));
    }
    match get("https://chatgpt.com/backend-api/wham/usage", &headers) {
        Ok(body) => parse_codex(&body),
        Err(e) => Usage::failed(Provider::Codex, e),
    }
}

pub fn parse_codex(body: &str) -> Usage {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return Usage::failed(Provider::Codex, "unexpected answer".into());
    };
    // Plus and Pro: 5 hours and a week. Free: one 30-day window.
    let window = |w: &Value| -> Option<(i64, Window)> {
        let used = w["used_percent"].as_f64()?;
        let secs = w["limit_window_seconds"].as_i64().unwrap_or(0);
        Some((secs, Window { label: label(secs), used: used.clamp(0.0, 100.0), resets_at: time(&w["reset_at"]) }))
    };
    let limits = &v["rate_limit"];
    let mut windows: Vec<_> = [window(&limits["primary_window"]), window(&limits["secondary_window"])].into_iter().flatten().collect();
    windows.sort_by_key(|(secs, _)| *secs);
    Usage { provider: Provider::Codex, windows: windows.into_iter().map(|(_, w)| w).collect(), error: None }
}

// ── plumbing ─────────────────────────────────────────────────────────────

/// GET with curl; headers go through stdin (`-K -`), not the command line.
fn get(url: &str, headers: &[String]) -> Result<String, String> {
    let mut child = Command::new("curl")
        .args(["-sS", "--max-time", "15", "-K", "-", "-w", "\n%{http_code}", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "curl not found".to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        for h in headers {
            let _ = writeln!(stdin, "header = \"{}\"", h.replace('\\', "\\\\").replace('"', "\\\""));
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    match code.trim() {
        "200" => Ok(body.to_string()),
        "401" | "403" => Err(crate::i18n::tr("login expired: open the agent to renew it", "sesión caducada: abre el agente para renovarla").into()),
        "429" => Err(crate::i18n::tr("rate limited, retrying later", "demasiadas consultas, reintento luego").into()),
        "000" | "" => Err(crate::i18n::tr("offline", "sin conexión").into()),
        c => Err(format!("HTTP {c}")),
    }
}

/// ISO 8601 text or a Unix time (seconds or milliseconds) → Unix seconds.
fn time(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() {
        return Some(if n > 1e11 { (n / 1000.0) as i64 } else { n as i64 });
    }
    parse_iso(v.as_str()?)
}

/// `2026-12-22T15:00:00.123+00:00` / `…Z` → Unix seconds.
fn parse_iso(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    // Offset: after the seconds and any fraction.
    let rest = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match rest {
        "" | "Z" | "z" => 0,
        r => {
            let sign = if r.starts_with('-') { -1 } else { 1 };
            let hh = r.get(1..3)?.parse::<i64>().ok()?;
            let mm = r.get(r.len() - 2..)?.parse::<i64>().ok()?;
            sign * (hh * 3600 + mm * 60)
        }
    };
    // Days from civil (Howard Hinnant).
    let (y, m) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se - offset)
}

/// "2h 13m", "3d 4h", "45m": time until `at`.
pub fn until(at: i64, now: i64) -> String {
    let s = (at - now).max(0);
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{}m", m.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_answer() {
        let body = r#"{"five_hour":{"utilization":42.0,"resets_at":"2026-12-22T15:00:00.513+00:00"},
                       "seven_day":{"utilization":18.5,"resets_at":"2026-12-27T09:00:00Z"},
                       "seven_day_opus":null}"#;
        let u = parse_claude(body);
        assert_eq!(u.windows[0], Window { label: "5h".into(), used: 42.0, resets_at: Some(1_797_951_600) });
        assert_eq!((u.windows[1].label.as_str(), u.windows[1].used), ("7d", 18.5));
        assert_eq!(u.tightest().unwrap().used, 42.0);
        assert!(parse_claude("{}").windows.is_empty());
        assert!(parse_claude("<html>").error.is_some());
    }

    #[test]
    fn codex_answer() {
        let body = r#"{"plan_type":"plus","rate_limit":{"primary_window":{"used_percent":7,"limit_window_seconds":18000,"reset_at":1797951600},
                       "secondary_window":{"used_percent":61,"limit_window_seconds":604800,"reset_at":1798362000}}}"#;
        let u = parse_codex(body);
        assert_eq!(u.windows[0], Window { label: "5h".into(), used: 7.0, resets_at: Some(1_797_951_600) });
        assert_eq!((u.windows[1].label.as_str(), u.windows[1].used), ("7d", 61.0));
        assert_eq!(u.tightest().unwrap().label, "7d");
        // Free plan: a single 30-day window.
        let free = r#"{"plan_type":"free","rate_limit":{"primary_window":{"used_percent":0,"limit_window_seconds":2592000,"reset_at":1800530374},"secondary_window":null}}"#;
        let u = parse_codex(free);
        assert_eq!(u.windows.len(), 1);
        assert_eq!(u.windows[0].label, "30d");
    }

    #[test]
    fn credentials_and_expiry() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"t0k","expiresAt":2000000000000}}"#;
        assert_eq!(claude_token_from(raw, 1_900_000_000), Ok("t0k".into()));
        assert!(claude_token_from(raw, 2_100_000_000).is_err(), "expired");
        assert!(claude_token_from("{}", 0).is_err());
    }

    #[test]
    fn times() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-12-22T15:00:00.513+00:00"), Some(1_797_951_600));
        assert_eq!(parse_iso("2026-12-22T16:00:00+01:00"), Some(1_797_951_600));
        assert_eq!(time(&serde_json::json!(1_797_951_600_000i64)), Some(1_797_951_600));
        assert_eq!(until(1000 + 2 * 3600 + 13 * 60, 1000), "2h 13m");
        assert_eq!(until(1000 + 3 * 86400 + 4 * 3600, 1000), "3d 4h");
        assert_eq!(until(1000 + 30, 1000), "1m");
    }

    #[test]
    fn models_list() {
        let body = r#"{"data":[{"id":"claude-opus-5-6","display_name":"Claude Opus 5.6"},{"id":"x"},{"nope":1}],"has_more":false}"#;
        assert_eq!(parse_models(body), [("claude-opus-5-6".into(), "Claude Opus 5.6".into()), ("x".into(), "x".into())]);
        assert!(parse_models("not json").is_empty());
    }

}
