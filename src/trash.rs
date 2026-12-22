//! Deleting from the file panel moves things to the system Trash, never
//! removes them: they can be put back from Finder.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::i18n::tr;

/// `~/.Trash` on macOS, the XDG trash elsewhere.
pub fn trash_dir() -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").context(tr("no $HOME", "sin $HOME"))?);
    if cfg!(target_os = "macos") {
        Ok(home.join(".Trash"))
    } else {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
        Ok(data.join("Trash/files"))
    }
}

/// Move `path` into `trash`, renaming to `name 2.ext`, `name 3.ext`… if
/// taken. Returns where it went.
pub fn move_to(trash: &Path, path: &Path) -> Result<PathBuf> {
    std::fs::symlink_metadata(path).with_context(|| trf!("{} does not exist", "{} no existe", path.display()))?;
    let target = free_name(trash, path)?;
    match std::fs::rename(path, &target) {
        Ok(()) => {
            write_xdg_info(trash, &target, path);
            Ok(target)
        }
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            bail!(trf!("{} is on another disk; delete it from Finder", "{} está en otro disco; bórralo desde Finder", path.display()))
        }
        Err(e) => Err(e).with_context(|| trf!("move {} to the Trash", "mover {} a la Papelera", path.display())),
    }
}

/// Put a copy of the file `path` in `trash` (a backup before discarding
/// its changes). Returns where it went.
pub fn copy_to(trash: &Path, path: &Path) -> Result<PathBuf> {
    let target = free_name(trash, path)?;
    std::fs::copy(path, &target).with_context(|| trf!("copy {} to the Trash", "copiar {} a la Papelera", path.display()))?;
    write_xdg_info(trash, &target, path);
    Ok(target)
}

/// `trash/name`, or `name 2.ext`, `name 3.ext`… if taken.
fn free_name(trash: &Path, path: &Path) -> Result<PathBuf> {
    let name = path.file_name().context(tr("path without a name", "ruta sin nombre"))?.to_string_lossy().into_owned();
    std::fs::create_dir_all(trash).with_context(|| trf!("create {}", "crear {}", trash.display()))?;
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    let mut target = trash.join(&name);
    let mut n = 2;
    while std::fs::symlink_metadata(&target).is_ok() {
        target = trash.join(format!("{stem} {n}{ext}"));
        n += 1;
    }
    Ok(target)
}

/// The XDG trash wants a `.trashinfo` next to `files/` to restore things.
fn write_xdg_info(trash: &Path, target: &Path, original: &Path) {
    if cfg!(target_os = "macos") || !trash.ends_with("Trash/files") {
        return;
    }
    let (Some(info_dir), Some(name)) = (trash.parent().map(|p| p.join("info")), target.file_name()) else { return };
    let _ = std::fs::create_dir_all(&info_dir);
    let text = format!("[Trash Info]\nPath={}\n", original.display());
    let _ = std::fs::write(info_dir.join(format!("{}.trashinfo", name.to_string_lossy())), text);
}

/// Check that `rel` names something inside `root` (not the root itself).
pub fn inside(root: &Path, rel: &Path) -> Result<PathBuf> {
    use std::path::Component;
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        bail!(trf!("invalid path: {}", "ruta no válida: {}", rel.display()));
    }
    Ok(root.join(rel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn moves_files_and_folders_with_unique_names() {
        let d = TempDir::new();
        let trash = d.0.join("Trash");
        std::fs::create_dir_all(d.0.join("w/src")).unwrap();
        std::fs::write(d.0.join("w/a.rs"), "1").unwrap();
        std::fs::write(d.0.join("w/src/x"), "").unwrap();
        let t1 = move_to(&trash, &d.0.join("w/a.rs")).unwrap();
        assert_eq!(t1, trash.join("a.rs"));
        assert!(!d.0.join("w/a.rs").exists());
        std::fs::write(d.0.join("w/a.rs"), "2").unwrap();
        assert_eq!(move_to(&trash, &d.0.join("w/a.rs")).unwrap(), trash.join("a 2.rs"));
        assert_eq!(std::fs::read_to_string(trash.join("a.rs")).unwrap(), "1", "earlier one kept");
        assert_eq!(move_to(&trash, &d.0.join("w/src")).unwrap(), trash.join("src"));
        assert!(trash.join("src/x").exists());
        assert!(move_to(&trash, &d.0.join("w/nada")).is_err());
    }

    #[test]
    fn only_paths_inside_the_workspace() {
        let root = Path::new("/w");
        assert_eq!(inside(root, Path::new("src/a.rs")).unwrap(), PathBuf::from("/w/src/a.rs"));
        assert!(inside(root, Path::new("")).is_err());
        assert!(inside(root, Path::new("../x")).is_err());
        assert!(inside(root, Path::new("/etc/x")).is_err());
        assert!(inside(root, Path::new("a/../../x")).is_err());
    }
}
