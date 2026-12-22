//! The files panel's dealings with the desktop: show a file in Finder (or
//! the Linux file manager), Quick Look, images drawn in the terminal, and
//! copying files in (pasted or dropped paths).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// How a file is best looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    /// Drawn inside deck (kitty graphics, which Ghostty speaks).
    Image,
    /// Video, audio, PDF: Quick Look (or the default app on Linux).
    Preview,
    /// Text: the editor.
    Text,
}

pub fn media(path: &Path) -> Media {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "ico" => Media::Image,
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "pdf" => {
            Media::Preview
        }
        _ => Media::Text,
    }
}

/// Start a desktop program and forget it (reaped in the background).
fn launch(cmd: &mut Command) -> Result<()> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Show `path` in Finder, selected; on Linux open its folder.
pub fn reveal(path: &Path) -> Result<()> {
    if cfg!(target_os = "macos") {
        launch(Command::new("open").arg("-R").arg(path)).context("open -R")
    } else {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        launch(Command::new("xdg-open").arg(dir)).context("xdg-open")
    }
}

/// Quick Look on macOS (plays videos too); the default app on Linux.
pub fn quick_look(path: &Path) -> Result<()> {
    if cfg!(target_os = "macos") {
        launch(Command::new("qlmanage").arg("-p").arg(path)).context("qlmanage")
    } else {
        launch(Command::new("xdg-open").arg(path)).context("xdg-open")
    }
}

/// Paths in pasted text: what Ghostty sends when files are dropped on it
/// (shell-escaped, space separated), one per line, quoted, or `file://`
/// URLs. Only absolute ones.
pub fn parse_paths(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    let mut push = |s: &mut String| {
        let t = std::mem::take(s);
        let t = t.strip_prefix("file://").map(percent_decode).unwrap_or(t);
        if t.starts_with('/') {
            out.push(PathBuf::from(t));
        }
    };
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', None) => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ('\'' | '"', None) => quote = Some(c),
            (q, Some(open)) if q == open => quote = None,
            (c, None) if c.is_whitespace() => push(&mut cur),
            (c, _) => cur.push(c),
        }
    }
    push(&mut cur);
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Copy files and folders into `dest`. A name already there gets " copy"
/// (then " copy 2"…), like Finder. Returns the names created.
pub fn copy_into(sources: &[PathBuf], dest: &Path) -> Result<Vec<String>> {
    if !dest.is_dir() {
        bail!("{} is not a folder", dest.display());
    }
    let mut made = Vec::new();
    for src in sources {
        let meta = std::fs::symlink_metadata(src).with_context(|| format!("{}", src.display()))?;
        if meta.is_dir() && dest.starts_with(src) {
            bail!("{} can't go inside itself", src.display());
        }
        let name = src.file_name().with_context(|| format!("{}", src.display()))?;
        let to = free_name(dest, Path::new(name));
        if meta.is_dir() {
            copy_dir(src, &to)?;
        } else {
            std::fs::copy(src, &to).with_context(|| format!("{} → {}", src.display(), to.display()))?;
        }
        made.push(to.file_name().unwrap_or_default().to_string_lossy().into_owned());
    }
    Ok(made)
}

fn copy_dir(src: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir(to).with_context(|| format!("{}", to.display()))?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let ty = e.file_type()?;
        let target = to.join(e.file_name());
        if ty.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else if ty.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(e.path())?, &target)?;
        } else {
            std::fs::copy(e.path(), &target)?;
        }
    }
    Ok(())
}

/// `dest/name`, or `dest/stem copy.ext`, `dest/stem copy 2.ext`… if taken.
fn free_name(dest: &Path, name: &Path) -> PathBuf {
    let first = dest.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ext = name.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| dest.join(if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") }))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .expect("some free name")
}

// ── images in the terminal ───────────────────────────────────────────────

/// Width and height of a PNG, from its header.
pub fn png_size(path: &Path) -> Option<(u32, u32)> {
    let mut head = [0u8; 24];
    std::io::Read::read_exact(&mut std::fs::File::open(path).ok()?, &mut head).ok()?;
    if &head[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    Some((w, h))
}

/// A PNG of `path`: itself, or a conversion in `cache` (sips on macOS,
/// ImageMagick elsewhere).
pub fn as_png(path: &Path, cache: &Path) -> Result<PathBuf> {
    if png_size(path).is_some() {
        return Ok(path.to_path_buf());
    }
    std::fs::create_dir_all(cache)?;
    let out = cache.join("preview.png");
    let _ = std::fs::remove_file(&out);
    let ok = if cfg!(target_os = "macos") {
        Command::new("sips")
            .args(["-s", "format", "png"])
            .arg(path)
            .arg("--out")
            .arg(&out)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    } else {
        ["magick", "convert"].iter().any(|bin| {
            Command::new(bin)
                .arg(format!("{}[0]", path.display()))
                .arg(&out)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    };
    if !ok || png_size(&out).is_none() {
        bail!("can't read this image");
    }
    Ok(out)
}

/// Cells (cols, rows) an image of `px` pixels takes to fit `room` cells,
/// keeping its shape, never more than 4× its size. `cell` is one cell in
/// pixels.
pub fn fit(px: (u32, u32), cell: (f64, f64), room: (u16, u16)) -> (u16, u16) {
    let (w, h) = (px.0.max(1) as f64, px.1.max(1) as f64);
    let scale = (room.0 as f64 * cell.0 / w).min(room.1 as f64 * cell.1 / h).min(4.0);
    let cols = ((w * scale / cell.0).round() as u16).clamp(1, room.0.max(1));
    let rows = ((h * scale / cell.1).round() as u16).clamp(1, room.1.max(1));
    (cols, rows)
}

/// Escape that draws the PNG at `png` at the cursor, `cols`×`rows` cells
/// (kitty graphics, file transmission, no replies).
pub fn kitty_place(png: &Path, cols: u16, rows: u16) -> String {
    let path = crate::base64(png.as_os_str().as_encoded_bytes());
    format!("\x1b_Ga=T,f=100,t=f,c={cols},r={rows},C=1,q=2;{path}\x1b\\")
}

/// Escape that removes every image deck drew.
pub const KITTY_CLEAR: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

/// Draw `png` centered in `area` (cells), `cell` being one cell in pixels.
pub fn show_image(out: &mut impl Write, png: &Path, area: ratatui::layout::Rect, cell: (f64, f64)) -> Result<()> {
    let px = png_size(png).context("not a PNG")?;
    let (cols, rows) = fit(px, cell, (area.width, area.height));
    let x = area.x + (area.width - cols) / 2;
    let y = area.y + (area.height - rows) / 2;
    write!(out, "\x1b7\x1b[{};{}H{}\x1b8", y + 1, x + 1, kitty_place(png, cols, rows))?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn kinds() {
        assert_eq!(media(Path::new("a/B.PNG")), Media::Image);
        assert_eq!(media(Path::new("clip.mov")), Media::Preview);
        assert_eq!(media(Path::new("doc.pdf")), Media::Preview);
        assert_eq!(media(Path::new("main.rs")), Media::Text);
        assert_eq!(media(Path::new("icon.svg")), Media::Text);
    }

    #[test]
    fn dropped_and_pasted_paths() {
        // Ghostty drops: shell-escaped, space separated.
        assert_eq!(
            parse_paths("/Users/me/My\\ File.png /tmp/b.txt"),
            vec![PathBuf::from("/Users/me/My File.png"), PathBuf::from("/tmp/b.txt")]
        );
        assert_eq!(parse_paths("'/a b/c'\n\"/d e\""), vec![PathBuf::from("/a b/c"), PathBuf::from("/d e")]);
        assert_eq!(parse_paths("file:///tmp/a%20b.png"), vec![PathBuf::from("/tmp/a b.png")]);
        assert!(parse_paths("hello world").is_empty());
    }

    #[test]
    fn copies_files_and_folders_without_overwriting() {
        let d = TempDir::new();
        let (src, dest) = (d.0.join("src"), d.0.join("dest"));
        std::fs::create_dir_all(src.join("dir/sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("a.txt"), "A").unwrap();
        std::fs::write(src.join("dir/sub/x"), "X").unwrap();
        std::fs::write(dest.join("a.txt"), "old").unwrap();

        let made = copy_into(&[src.join("a.txt"), src.join("dir")], &dest).unwrap();
        assert_eq!(made, vec!["a copy.txt", "dir"]);
        assert_eq!(std::fs::read_to_string(dest.join("a.txt")).unwrap(), "old", "never overwritten");
        assert_eq!(std::fs::read_to_string(dest.join("a copy.txt")).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(dest.join("dir/sub/x")).unwrap(), "X");
        assert_eq!(copy_into(&[src.join("a.txt")], &dest).unwrap(), vec!["a copy 2.txt"]);
        // A folder can't be pasted inside itself.
        assert!(copy_into(std::slice::from_ref(&src), &src.join("dir")).is_err());
    }

    #[test]
    fn image_size_and_fit() {
        let d = TempDir::new();
        let p = d.0.join("i.png");
        let mut head = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        head.extend(800u32.to_be_bytes());
        head.extend(400u32.to_be_bytes());
        std::fs::write(&p, &head).unwrap();
        assert_eq!(png_size(&p), Some((800, 400)));
        // 10×20 px cells, 100×30 cells of room: width-bound, keeps 2:1.
        assert_eq!(fit((800, 400), (10.0, 20.0), (40, 30)), (40, 10));
        assert_eq!(fit((800, 400), (10.0, 20.0), (100, 10)), (40, 10));
        // Tiny icons grow at most 4×.
        assert_eq!(fit((16, 16), (8.0, 16.0), (100, 50)), (8, 4));
        assert!(kitty_place(&p, 4, 2).starts_with("\x1b_Ga=T,f=100,t=f,c=4,r=2,C=1,q=2;"));
    }
}
