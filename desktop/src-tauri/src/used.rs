//! When each console was last used, also those opened days ago that this
//! window never showed: the system keeps when each terminal was written to.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;

use deck::hooks::TAB_ENV;
use serde::Serialize;

use crate::typed::{Info, all_pids, info, name, started_with, var};
use crate::{Res, err};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Used {
    /// Last thing written in it, in milliseconds.
    last: i64,
    /// The program in front, unless it is only the shell.
    program: Option<String>,
}

const SHELLS: [&str; 6] = ["zsh", "bash", "sh", "fish", "login", "nu"];

/// Terminals by their device number → last written.
fn terminals() -> HashMap<u32, i64> {
    let Ok(dir) = std::fs::read_dir("/dev") else { return HashMap::new() };
    dir.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("ttys"))
        .filter_map(|e| std::fs::metadata(e.path()).ok())
        .map(|m| (m.rdev() as u32, m.mtime() * 1000 + m.mtime_nsec() / 1_000_000))
        .collect()
}

/// Tab → its use. A console with only the system's shell is missing: macOS
/// doesn't tell what that one was started with.
fn look() -> HashMap<String, Used> {
    // SAFETY: it only returns a number.
    let me = unsafe { libc::getuid() };
    let mine: Vec<(i32, Info)> = all_pids().into_iter().filter_map(|p| Some((p, info(p)?))).filter(|(_, i)| i.pbi_uid == me).collect();
    // Those whose first program was opened by a daemon of Deck.
    let decks: HashSet<u32> = mine.iter().filter(|(_, i)| name(i).starts_with("deck")).map(|(p, _)| *p as u32).collect();
    let ours: HashSet<u32> = mine.iter().filter(|(_, i)| decks.contains(&i.pbi_ppid)).map(|(_, i)| i.e_tdev).collect();
    let times = terminals();
    let mut all = HashMap::new();
    for dev in ours {
        let Some(last) = times.get(&dev) else { continue };
        let here = || mine.iter().filter(|(_, i)| i.e_tdev == dev);
        let tab = here().find_map(|(p, _)| var(&started_with(*p)?.1, TAB_ENV));
        let Some(tab) = tab else { continue };
        let front = here().find(|(p, i)| i.e_tpgid as i32 == *p).map(|(_, i)| name(i));
        let program = front.filter(|n| !SHELLS.contains(&n.trim_start_matches('-')));
        all.insert(tab.to_string_lossy().into_owned(), Used { last: *last, program });
    }
    all
}

#[tauri::command]
pub async fn consoles_used() -> Res<HashMap<String, Used>> {
    tauri::async_runtime::spawn_blocking(look).await.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_terminals() {
        // None open is possible (a build machine); none from the future.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        assert!(terminals().values().all(|t| *t > 0 && *t < now + 60_000));
        look();
    }

    /// `cargo test real_consoles -- --ignored --nocapture`, with Deck open.
    #[test]
    #[ignore]
    fn real_consoles() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        let from = std::time::Instant::now();
        let all = look();
        println!("{} consoles in {:?}", all.len(), from.elapsed());
        for u in all.values() {
            println!("{} s ago, {:?}", (now - u.last) / 1000, u.program);
        }
    }
}
