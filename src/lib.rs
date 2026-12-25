//! deck as a library: the TUI (`src/main.rs`) and the desktop app
//! (`desktop/`) share the daemon protocol, state, git and agent code.

#[macro_use]
pub mod i18n;
pub mod agents;
pub mod app;
pub mod automation;
pub mod automate;
pub mod autoform;
pub mod client;
pub mod config;
pub mod cron;
pub mod daemon;
pub mod dialog;
#[cfg(test)]
pub mod fake;
pub mod git;
pub mod hooks;
pub mod integrations;
pub mod swap;
pub mod vimrc;
pub mod input;
// Model variants for later milestones (agents, git status) are not built yet.
#[allow(dead_code)]
pub mod model;
pub mod models;
pub mod mouse;
pub mod palette;
pub mod protocol;
pub mod state;
pub mod side;
pub mod history;
pub mod scm;
pub mod term;
pub mod trash;
#[cfg(test)]
pub mod testutil;
#[cfg(test)]
pub mod shots;
pub mod ui;
pub mod usage;
pub mod files;
pub mod markdown;

/// Standard base64 (with padding).
pub fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod base64_tests {
    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64("hola ñ".as_bytes()), "aG9sYSDDsQ==");
    }
}
