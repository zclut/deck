//! Images pasted in a console or in a chat. Agents take an image by its
//! path, so what is on the clipboard is kept in a file for them to read.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use deck::i18n::tr;

use crate::{Res, err};

/// How long one is kept: the agent reads it at once, and again if it wants.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

fn decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut n) = (0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

/// By its first bytes: only what the agents can read.
fn kind(d: &[u8]) -> Option<&'static str> {
    match d {
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

fn save(dir: &Path, data: &[u8]) -> Res<PathBuf> {
    let ext = kind(data).ok_or_else(|| tr("that image can't be pasted: only PNG, JPEG, GIF and WebP", "esa imagen no se puede pegar: solo PNG, JPEG, GIF y WebP"))?;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(err)?;
    for old in fs::read_dir(dir).map_err(err)?.filter_map(Result::ok) {
        let ours = old.file_name().to_string_lossy().starts_with("pasted-");
        let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if ours && age.is_some_and(|a| a > KEEP) {
            let _ = fs::remove_file(old.path());
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(err)?.as_nanos();
    let path = dir.join(format!("pasted-{now}.{ext}"));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(err)?;
    f.write_all(data).map_err(err)?;
    Ok(path)
}

/// Keep a pasted image (base64) and tell where.
#[tauri::command]
pub async fn image_save(data: String) -> Res<PathBuf> {
    let work = move || save(&std::env::temp_dir().join("deck-images"), &decode(&data).ok_or("bad data")?);
    tauri::async_runtime::spawn_blocking(work).await.map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_what_is_encoded() {
        for n in 0..70u8 {
            let d: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37) ^ n).collect();
            assert_eq!(decode(&deck::base64(&d)).unwrap(), d);
        }
        assert!(decode("a b").is_none());
    }

    #[test]
    fn keeps_images_only() {
        let dir = std::env::temp_dir().join(format!("deck-images-test-{}", std::process::id()));
        let p = save(&dir, b"\x89PNG\r\n\x1a\nrest").unwrap();
        assert!(p.extension().unwrap() == "png" && fs::read(&p).unwrap().ends_with(b"rest"));
        assert!(save(&dir, b"<svg/>").is_err());
        let old = fs::File::options().write(true).open(&p).unwrap();
        old.set_modified(SystemTime::now() - KEEP - Duration::from_secs(9)).unwrap();
        let q = save(&dir, &[0xff, 0xd8, 0xff, 0]).unwrap();
        assert!(!p.exists() && q.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
