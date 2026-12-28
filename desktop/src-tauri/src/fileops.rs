//! The Explorer's file operations, like VS Code's: new file and folder,
//! rename, delete (to the Trash), duplicate, copy/cut/paste and drag and
//! drop, from Finder or inside the tree.
//!
//! Nothing is ever overwritten silently: a name already taken comes back
//! as a conflict, and the web view asks to replace (the old one goes to the
//! Trash), keep both (" copy" names, like Finder) or cancel.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use deck::trf;
use deck::{files, trash};
use serde::{Deserialize, Serialize};

type Res<T> = std::result::Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

/// What to do with a name that is already taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnConflict {
    /// Do nothing; report the conflicts.
    Ask,
    /// The old one goes to the Trash.
    Replace,
    /// The new one gets a free name ("a copy.txt").
    Keep,
}

/// The result of a copy or move.
#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct Transfer {
    /// Paths created, relative to the workspace.
    pub done: Vec<String>,
    /// Names already taken in the destination (only with `OnConflict::Ask`;
    /// then nothing was done).
    pub conflicts: Vec<String>,
}

/// `root/rel`, checked to stay inside `root`; the root itself for "".
fn target_dir(root: &Path, rel: &str) -> Result<PathBuf> {
    if rel.is_empty() { Ok(root.to_path_buf()) } else { trash::inside(root, Path::new(rel)) }
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned()
}

/// A name typed by the user for one file: no folders, nothing special.
fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        bail!(trf!("invalid name: “{name}”", "nombre no válido: «{name}»"));
    }
    Ok(())
}

/// Make a file or folder at `rel` (folders on the way too, as VS Code does
/// for "a/b.txt"). Never replaces anything.
pub fn create(root: &Path, rel: &str, dir: bool) -> Result<PathBuf> {
    let rel = rel.trim_matches('/');
    for part in rel.split('/') {
        check_name(part)?;
    }
    let path = trash::inside(root, Path::new(rel))?;
    if exists(&path) {
        bail!(trf!("“{rel}” already exists", "«{rel}» ya existe"));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| trf!("create {}", "crear {}", parent.display()))?;
    }
    if dir {
        std::fs::create_dir(&path).with_context(|| trf!("create {}", "crear {}", path.display()))?;
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| trf!("create {}", "crear {}", path.display()))?;
    }
    Ok(path)
}

/// Rename `rel` to `name` in the same folder. Never replaces anything
/// (a change of case only is fine on a case-insensitive disk).
pub fn rename(root: &Path, rel: &str, name: &str) -> Result<PathBuf> {
    check_name(name)?;
    let from = trash::inside(root, Path::new(rel))?;
    let to = from.with_file_name(name);
    if to == from {
        return Ok(to);
    }
    let same_but_case = from.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == name.to_lowercase());
    if exists(&to) && !same_but_case {
        bail!(trf!("“{name}” already exists in that folder", "ya existe «{name}» en esa carpeta"));
    }
    std::fs::rename(&from, &to).with_context(|| trf!("rename {}", "renombrar {}", from.display()))?;
    Ok(to)
}

/// Move `rels` to the Trash folder `bin`. Returns how many went.
pub fn delete(root: &Path, bin: &Path, rels: &[String]) -> Result<usize> {
    for rel in rels {
        trash::move_to(bin, &trash::inside(root, Path::new(rel))?)?;
    }
    Ok(rels.len())
}

/// Copy (or move) `sources` (absolute paths, from Finder or the tree) into
/// `dest` (relative to `root`, "" for the root). Old things that are
/// replaced go to `bin`.
pub fn transfer(root: &Path, bin: &Path, sources: &[PathBuf], dest: &str, moving: bool, on: OnConflict) -> Result<Transfer> {
    let dest = target_dir(root, dest)?;
    if !dest.is_dir() {
        bail!(trf!("{} is not a folder", "{} no es una carpeta", dest.display()));
    }
    let mut out = Transfer::default();
    // Check everything first: either all is done or nothing.
    for src in sources {
        let meta = std::fs::symlink_metadata(src).with_context(|| trf!("{} doesn't exist", "{} no existe", src.display()))?;
        let name = src.file_name().with_context(|| trf!("{}: no name", "{}: sin nombre", src.display()))?;
        if meta.is_dir() && dest.starts_with(src) {
            bail!(trf!("can't move “{}” into itself", "no se puede meter «{}» dentro de sí misma", name.to_string_lossy()));
        }
        let to = dest.join(name);
        if to == *src {
            continue; // the same place: a move does nothing, a copy duplicates
        }
        if exists(&to) {
            if src.starts_with(&to) {
                bail!(trf!("“{}” contains what is being moved", "«{}» contiene lo que se mueve", name.to_string_lossy()));
            }
            out.conflicts.push(name.to_string_lossy().into_owned());
        }
    }
    if on == OnConflict::Ask && !out.conflicts.is_empty() {
        return Ok(out);
    }
    out.conflicts.clear();
    for src in sources {
        let name = src.file_name().expect("checked");
        let to = dest.join(name);
        if to == *src && moving {
            continue;
        }
        let taken = to != *src && exists(&to);
        if taken && on == OnConflict::Replace {
            trash::move_to(bin, &to)?;
        }
        if moving {
            let to = if taken && on == OnConflict::Keep { free_name(&dest, Path::new(name)) } else { to };
            std::fs::rename(src, &to).map_err(|e| {
                if e.raw_os_error() == Some(libc_exdev()) {
                    anyhow::anyhow!(trf!("{} is on another disk: copy it with ⌥", "{} está en otro disco: cópialo con ⌥", src.display()))
                } else {
                    anyhow::anyhow!(trf!("move {}: {e}", "mover {}: {e}", src.display()))
                }
            })?;
            out.done.push(rel_of(root, &to));
        } else {
            // Replaced (now free) or kept: copy_into picks "a copy.txt" if taken.
            for made in files::copy_into(std::slice::from_ref(src), &dest)? {
                out.done.push(rel_of(root, &dest.join(made)));
            }
        }
    }
    Ok(out)
}

/// EXDEV ("cross-device link") on macOS and Linux.
const fn libc_exdev() -> i32 {
    18
}

/// `dest/name`, or `dest/stem copy.ext`, `dest/stem copy 2.ext`… if taken
/// (the names `files::copy_into` gives).
fn free_name(dest: &Path, name: &Path) -> PathBuf {
    let first = dest.join(name);
    if !exists(&first) {
        return first;
    }
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ext = name.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| dest.join(if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") }))
        .find(|p| !exists(p))
        .expect("some free name")
}

/// Most empty folders listed.
const MAX_DIRS: usize = 2000;

/// Empty folders of the workspace (the tree is built from files, so they
/// would not show). In a repository ignored folders are left out, as
/// git sees them; elsewhere hidden and build folders.
fn empty_dirs(root: &Path, ignored: Option<&[String]>) -> Vec<String> {
    let ignored: Option<std::collections::HashSet<&Path>> = ignored.map(|l| l.iter().filter_map(|p| p.strip_suffix('/')).map(Path::new).collect());
    let skip = |rel: &Path, name: &str| match &ignored {
        Some(set) => name == ".git" || set.contains(rel),
        None => name.starts_with('.') || matches!(name, "node_modules" | "target" | "dist" | "build"),
    };
    let mut found = Vec::new();
    let mut stack = vec![PathBuf::new()];
    let mut seen = 0;
    while let Some(rel) = stack.pop() {
        seen += 1;
        if seen > 20 * MAX_DIRS || found.len() >= MAX_DIRS {
            break;
        }
        let Ok(read) = std::fs::read_dir(root.join(&rel)) else { continue };
        let mut any = false;
        for e in read.filter_map(Result::ok) {
            any = true;
            let name = e.file_name().to_string_lossy().into_owned();
            let path = rel.join(&name);
            if e.file_type().is_ok_and(|t| t.is_dir()) && !skip(&path, &name) {
                stack.push(path);
            }
        }
        if !any && !rel.as_os_str().is_empty() {
            found.push(rel.to_string_lossy().into_owned());
        }
    }
    found.sort();
    found
}

/// What the tree shows besides `git::list_files`: `ignored` (by git; folders
/// end in '/'), `closed` (other folders not read) and `kids`, the entries of
/// each folder of `open` that is one of those or inside one. They are read a
/// level at a time, when unfolded: node_modules can be huge.
#[derive(Debug, Hash, serde::Serialize)]
pub struct LeftOut {
    ignored: Vec<String>,
    closed: Vec<String>,
    kids: std::collections::BTreeMap<String, Vec<String>>,
}

fn left_out(root: &Path, open: &[String], ignored: Vec<String>, closed: Vec<String>) -> LeftOut {
    let mut kids = std::collections::BTreeMap::new();
    let tops: Vec<&Path> = ignored.iter().filter_map(|p| p.strip_suffix('/')).chain(closed.iter().map(String::as_str)).map(Path::new).collect();
    for rel in open {
        let p = Path::new(rel);
        let plain = p.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain || !tops.iter().any(|t| p.starts_with(t)) {
            continue;
        }
        let Ok(read) = std::fs::read_dir(root.join(p)) else { continue };
        let mut names: Vec<String> = read
            .filter_map(Result::ok)
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir())))
            .filter(|(n, _)| n != ".git" && n != ".DS_Store")
            .map(|(n, dir)| if dir { n + "/" } else { n })
            .take(5000)
            .collect();
        names.sort();
        kids.insert(rel.clone(), names);
    }
    LeftOut { ignored, closed, kids }
}

// ── commands ─────────────────────────────────────────────────────────────

fn bin() -> Res<PathBuf> {
    trash::trash_dir().map_err(err)
}

/// New file or folder; returns its path relative to the workspace.
#[tauri::command]
pub async fn fs_create(ws: PathBuf, rel: String, dir: bool) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || create(&ws, &rel, dir).map(|p| rel_of(&ws, &p)).map_err(err))
        .await
        .map_err(err)?
}

/// Rename in place; returns the new relative path.
#[tauri::command]
pub async fn fs_rename(ws: PathBuf, rel: String, name: String) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || rename(&ws, &rel, &name).map(|p| rel_of(&ws, &p)).map_err(err))
        .await
        .map_err(err)?
}

/// Everything the tree of a workspace shows.
#[derive(Debug, Hash, serde::Serialize)]
pub struct Look {
    files: Vec<String>,
    left: LeftOut,
    /// Empty folders.
    empty: Vec<String>,
}

fn look(root: &Path, open: &[String]) -> Look {
    if let Some(l) = deck::git::listing(root) {
        let empty = empty_dirs(root, Some(&l.ignored));
        return Look { files: l.files, left: left_out(root, open, l.ignored, l.closed), empty };
    }
    let files = deck::git::list_files(root).iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let (ignored, closed) = deck::git::left_out(root);
    Look { files, left: left_out(root, open, ignored, closed), empty: empty_dirs(root, None) }
}

/// The files of `ws`, with the folders in `open` unfolded, and a mark to
/// ask with next time: None if nothing changed since `known`.
#[tauri::command]
pub async fn fs_look(w: tauri::State<'_, crate::watch::Watcher>, ws: PathBuf, open: Vec<String>, known: Option<String>) -> Res<Option<(String, Look)>> {
    let at = ws.clone();
    let (look, open) = tauri::async_runtime::spawn_blocking(move || (look(&at, &open), open)).await.map_err(err)?;
    w.ignores(&ws, &look.left.ignored, &open);
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (&ws, &look).hash(&mut h);
    let mark = format!("{:x}", h.finish());
    Ok((known.as_deref() != Some(&mark)).then_some((mark, look)))
}

/// To the Trash (it can be put back from Finder).
#[tauri::command]
pub async fn fs_delete(ws: PathBuf, rels: Vec<String>) -> Res<usize> {
    let bin = bin()?;
    tauri::async_runtime::spawn_blocking(move || delete(&ws, &bin, &rels).map_err(err)).await.map_err(err)?
}

/// Copy or move into a folder of the workspace. `conflict`: "ask",
/// "replace" or "keep".
#[tauri::command]
pub async fn fs_transfer(ws: PathBuf, sources: Vec<PathBuf>, dest: String, moving: bool, conflict: OnConflict) -> Res<Transfer> {
    let bin = bin()?;
    tauri::async_runtime::spawn_blocking(move || transfer(&ws, &bin, &sources, &dest, moving, conflict).map_err(err))
        .await
        .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_out_reads_ignored_folders_when_open() {
        let s = Scratch::new("leftout");
        for f in [".gitignore", ".env", "src/a.rs", "node_modules/x/i.js", "node_modules/.bin/y", ".hid/z"] {
            s.write(f, "");
        }
        let open = ["node_modules", "node_modules/x", "src", "../bin", "node_modules/../../bin"].map(String::from);
        // Not a repository: hidden and build folders, closed.
        let l = look(&s.ws(), &open).left;
        assert_eq!((l.ignored.len(), &l.closed[..]), (0, &[".hid".to_string(), "node_modules".into()][..]));
        s.write(".gitignore", "node_modules/\n.env\n");
        std::process::Command::new("git").args(["init", "-q"]).current_dir(s.ws()).output().unwrap();
        let l = look(&s.ws(), &open).left;
        assert_eq!(l.ignored, [".env", "node_modules/"]);
        assert!(l.closed.is_empty());
        assert_eq!(l.kids.keys().collect::<Vec<_>>(), ["node_modules", "node_modules/x"], "only inside what was left out");
        assert_eq!(l.kids["node_modules"], [".bin/", "x/"]);
        assert_eq!(l.kids["node_modules/x"], ["i.js"]);
    }

    /// A scratch folder, removed when dropped.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Self {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let p = std::env::temp_dir().join(format!("deck-fileops-{tag}-{}-{stamp}", std::process::id()));
            std::fs::create_dir_all(p.join("ws")).unwrap();
            std::fs::create_dir_all(p.join("bin")).unwrap();
            Scratch(p)
        }
        fn ws(&self) -> PathBuf {
            self.0.join("ws")
        }
        fn bin(&self) -> PathBuf {
            self.0.join("bin")
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.ws().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn read(&self, rel: &str) -> String {
            std::fs::read_to_string(self.ws().join(rel)).unwrap()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_files_and_folders_without_replacing() {
        let s = Scratch::new("create");
        create(&s.ws(), "a.txt", false).unwrap();
        assert!(s.ws().join("a.txt").is_file());
        create(&s.ws(), "src/deep/b.rs", false).unwrap();
        assert!(s.ws().join("src/deep/b.rs").is_file());
        create(&s.ws(), "docs", true).unwrap();
        assert!(s.ws().join("docs").is_dir());
        s.write("a.txt", "keep");
        assert!(create(&s.ws(), "a.txt", false).is_err());
        assert!(create(&s.ws(), "docs", true).is_err());
        assert_eq!(s.read("a.txt"), "keep");
        assert!(create(&s.ws(), "../out.txt", false).is_err());
        assert!(create(&s.ws(), "", false).is_err());
        assert!(create(&s.ws(), "a/../../x", false).is_err());
    }

    #[test]
    fn renames_in_place_never_over_another() {
        let s = Scratch::new("rename");
        s.write("src/a.rs", "A");
        s.write("src/b.rs", "B");
        assert_eq!(rename(&s.ws(), "src/a.rs", "c.rs").unwrap(), s.ws().join("src/c.rs"));
        assert_eq!(s.read("src/c.rs"), "A");
        assert!(rename(&s.ws(), "src/c.rs", "b.rs").is_err());
        assert_eq!(s.read("src/b.rs"), "B");
        assert!(rename(&s.ws(), "src/c.rs", "x/y.rs").is_err());
        assert!(rename(&s.ws(), "src/c.rs", "..").is_err());
        // Only the case changes.
        rename(&s.ws(), "src/c.rs", "C.rs").unwrap();
        assert!(std::fs::read_dir(s.ws().join("src")).unwrap().any(|e| e.unwrap().file_name() == "C.rs"));
        // Folders too.
        rename(&s.ws(), "src", "lib").unwrap();
        assert_eq!(s.read("lib/b.rs"), "B");
    }

    #[test]
    fn deletes_to_the_trash() {
        let s = Scratch::new("delete");
        s.write("a.txt", "A");
        s.write("dir/x", "X");
        assert_eq!(delete(&s.ws(), &s.bin(), &["a.txt".into(), "dir".into()]).unwrap(), 2);
        assert!(!s.ws().join("a.txt").exists() && !s.ws().join("dir").exists());
        assert_eq!(std::fs::read_to_string(s.bin().join("a.txt")).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(s.bin().join("dir/x")).unwrap(), "X");
        assert!(delete(&s.ws(), &s.bin(), &["../bin".into()]).is_err());
    }

    #[test]
    fn copies_in_from_outside_asking_on_conflicts() {
        let s = Scratch::new("copy");
        let outside = s.0.join("finder");
        std::fs::create_dir_all(outside.join("pics")).unwrap();
        std::fs::write(outside.join("a.txt"), "new").unwrap();
        std::fs::write(outside.join("pics/p.png"), "P").unwrap();
        s.write("a.txt", "old");
        std::fs::create_dir_all(s.ws().join("docs")).unwrap();
        let src = [outside.join("a.txt"), outside.join("pics")];

        // Ask: nothing is done, the taken name comes back.
        let t = transfer(&s.ws(), &s.bin(), &src, "", false, OnConflict::Ask).unwrap();
        assert_eq!(t, Transfer { done: vec![], conflicts: vec!["a.txt".into()] });
        assert!(!s.ws().join("pics").exists());
        assert_eq!(s.read("a.txt"), "old");

        // Keep both.
        let t = transfer(&s.ws(), &s.bin(), &src, "", false, OnConflict::Keep).unwrap();
        assert_eq!(t.done, vec!["a copy.txt", "pics"]);
        assert_eq!((s.read("a.txt").as_str(), s.read("a copy.txt").as_str()), ("old", "new"));
        assert_eq!(s.read("pics/p.png"), "P");
        assert!(outside.join("a.txt").exists(), "a copy leaves the source");

        // Replace: the old one goes to the Trash.
        let t = transfer(&s.ws(), &s.bin(), &src[..1], "", false, OnConflict::Replace).unwrap();
        assert_eq!(t.done, vec!["a.txt"]);
        assert_eq!(s.read("a.txt"), "new");
        assert_eq!(std::fs::read_to_string(s.bin().join("a.txt")).unwrap(), "old");

        // Into a subfolder, no conflict.
        let t = transfer(&s.ws(), &s.bin(), &src[..1], "docs", false, OnConflict::Ask).unwrap();
        assert_eq!(t.done, vec!["docs/a.txt"]);
        // Not outside the workspace, not into a file.
        assert!(transfer(&s.ws(), &s.bin(), &src[..1], "../x", false, OnConflict::Ask).is_err());
        assert!(transfer(&s.ws(), &s.bin(), &src[..1], "a.txt", false, OnConflict::Ask).is_err());
    }

    #[test]
    fn duplicates_in_the_same_folder() {
        let s = Scratch::new("dup");
        s.write("src/a.rs", "A");
        let a = s.ws().join("src/a.rs");
        let t = transfer(&s.ws(), &s.bin(), std::slice::from_ref(&a), "src", false, OnConflict::Ask).unwrap();
        assert_eq!(t.done, vec!["src/a copy.rs"]);
        let t = transfer(&s.ws(), &s.bin(), std::slice::from_ref(&a), "src", false, OnConflict::Ask).unwrap();
        assert_eq!(t.done, vec!["src/a copy 2.rs"]);
        assert_eq!(s.read("src/a copy 2.rs"), "A");
    }

    #[test]
    fn lists_empty_folders() {
        let s = Scratch::new("empty");
        s.write("full/a.txt", "A");
        std::fs::create_dir_all(s.ws().join("e1")).unwrap();
        std::fs::create_dir_all(s.ws().join("full/e2")).unwrap();
        std::fs::create_dir_all(s.ws().join("node_modules/x")).unwrap();
        std::fs::create_dir_all(s.ws().join(".hidden/x")).unwrap();
        // Not a repository: a walk.
        assert_eq!(look(&s.ws(), &[]).empty, vec!["e1", "full/e2"]);
        // A repository: git's view, ignored folders left out.
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(s.ws()).output();
        if git(&["init", "-q"]).is_ok_and(|o| o.status.success()) {
            s.write(".gitignore", "ign/\n");
            std::fs::create_dir_all(s.ws().join("ign/x")).unwrap();
            assert_eq!(look(&s.ws(), &[]).empty, vec![".hidden/x", "e1", "full/e2", "node_modules/x"]);
        }
    }

    #[test]
    fn moves_inside_the_tree() {
        let s = Scratch::new("move");
        s.write("a.txt", "A");
        s.write("src/lib/x.rs", "X");
        s.write("docs/a.txt", "docs");
        let ws = s.ws();

        // Into a folder.
        let t = transfer(&ws, &s.bin(), &[ws.join("src/lib")], "docs", true, OnConflict::Ask).unwrap();
        assert_eq!(t.done, vec!["docs/lib"]);
        assert_eq!(s.read("docs/lib/x.rs"), "X");
        assert!(!ws.join("src/lib").exists());

        // Same folder: nothing happens.
        let t = transfer(&ws, &s.bin(), &[ws.join("a.txt")], "", true, OnConflict::Ask).unwrap();
        assert_eq!(t, Transfer::default());
        assert_eq!(s.read("a.txt"), "A");

        // Never into itself or its own subfolder.
        assert!(transfer(&ws, &s.bin(), &[ws.join("docs")], "docs", true, OnConflict::Ask).is_err());
        assert!(transfer(&ws, &s.bin(), &[ws.join("docs")], "docs/lib", true, OnConflict::Ask).is_err());
        assert!(ws.join("docs/lib/x.rs").exists());

        // Conflicts: ask, keep both, replace.
        let t = transfer(&ws, &s.bin(), &[ws.join("a.txt")], "docs", true, OnConflict::Ask).unwrap();
        assert_eq!(t.conflicts, vec!["a.txt"]);
        assert!(ws.join("a.txt").exists());
        let t = transfer(&ws, &s.bin(), &[ws.join("a.txt")], "docs", true, OnConflict::Keep).unwrap();
        assert_eq!(t.done, vec!["docs/a copy.txt"]);
        assert_eq!(s.read("docs/a copy.txt"), "A");
        assert_eq!(s.read("docs/a.txt"), "docs");
        assert!(!ws.join("a.txt").exists());
        s.write("a.txt", "A2");
        transfer(&ws, &s.bin(), &[ws.join("a.txt")], "docs", true, OnConflict::Replace).unwrap();
        assert_eq!(s.read("docs/a.txt"), "A2");
        assert_eq!(std::fs::read_to_string(s.bin().join("a.txt")).unwrap(), "docs");

        // Replacing the folder that holds what moves would lose it.
        s.write("x/x/f", "F");
        assert!(transfer(&ws, &s.bin(), &[ws.join("x/x")], "", true, OnConflict::Replace).is_err());
        assert_eq!(s.read("x/x/f"), "F");
    }
}
