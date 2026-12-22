//! State of the right panel: file explorer and git changes of the active
//! workspace. Git data comes from `git::status` (run in the background);
//! the tree is read from disk when it changes or a folder is opened.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideView {
    Files,
    Changes,
    /// Commit history (`crate::history`).
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitMark {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Ignored,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub depth: usize,
    pub name: String,
    /// Path relative to the workspace root.
    pub rel: PathBuf,
    pub is_dir: bool,
    pub expanded: bool,
    pub git: Option<GitMark>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeSection {
    Conflicts,
    Staged,
    Unstaged,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeEntry {
    pub section: ChangeSection,
    /// Relative to the workspace root (the new name for renames).
    pub path: String,
    pub orig: Option<String>,
    pub mark: GitMark,
    /// None for binary files or when unknown.
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitStatus {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<ChangeEntry>,
    /// Ignored paths; directories end with `/`.
    pub ignored: Vec<String>,
}

/// Most entries read from one directory.
const MAX_DIR_ENTRIES: usize = 1000;

#[derive(Debug, Clone)]
pub struct SidePanel {
    pub view: SideView,
    /// Workspace shown; None until the first one is set.
    pub root: Option<PathBuf>,
    /// Open folders per workspace root.
    expanded: HashMap<PathBuf, HashSet<PathBuf>>,
    /// None while loading; Err when the folder is not a git repo.
    pub git: Option<Result<GitStatus, String>>,
    pub files: Vec<FileEntry>,
    pub files_cursor: usize,
    pub changes_cursor: usize,
    pub history: crate::history::History,
}

impl Default for SidePanel {
    fn default() -> Self {
        SidePanel {
            view: SideView::Files,
            root: None,
            expanded: HashMap::new(),
            git: None,
            files: Vec::new(),
            files_cursor: 0,
            changes_cursor: 0,
            history: Default::default(),
        }
    }
}

impl SidePanel {
    pub fn changes(&self) -> &[ChangeEntry] {
        match &self.git {
            Some(Ok(s)) => &s.changes,
            _ => &[],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        match self.view {
            SideView::Files => self.files.len(),
            SideView::Changes => self.changes().len(),
            SideView::History => self.history.len(),
        }
    }

    pub fn cursor(&self) -> usize {
        match self.view {
            SideView::Files => self.files_cursor,
            SideView::Changes => self.changes_cursor,
            SideView::History => self.history.cursor,
        }
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let len = self.len();
        if len == 0 {
            return;
        }
        let next = (self.cursor() as isize + delta).clamp(0, len as isize - 1) as usize;
        match self.view {
            SideView::Files => self.files_cursor = next,
            SideView::Changes => self.changes_cursor = next,
            SideView::History => self.history.cursor = next,
        }
    }

    /// Show another workspace. Git data is dropped until it is reloaded.
    pub fn set_root(&mut self, root: &Path) {
        if self.root.as_deref() == Some(root) {
            return;
        }
        self.root = Some(root.to_path_buf());
        self.git = None;
        self.files_cursor = 0;
        self.changes_cursor = 0;
        self.history.reset(Some(root));
        self.rebuild();
    }

    /// New git data for `root` (ignored if another workspace is shown).
    pub fn set_git(&mut self, root: &Path, status: Result<GitStatus, String>) {
        if self.root.as_deref() != Some(root) {
            return;
        }
        if self.git.as_ref() == Some(&status) {
            return;
        }
        // Keep the cursor on the same change when the list moves.
        let current = self.changes().get(self.changes_cursor).map(|c| (c.section, c.path.clone()));
        self.git = Some(status);
        if let Some(cur) = current
            && let Some(i) = self.changes().iter().position(|c| (c.section, c.path.clone()) == cur)
        {
            self.changes_cursor = i;
        }
        self.changes_cursor = self.changes_cursor.min(self.changes().len().saturating_sub(1));
        self.rebuild();
    }

    /// Re-read the tree from disk, keeping the cursor on the same path.
    pub fn rebuild(&mut self) {
        let current = self.files.get(self.files_cursor).map(|e| e.rel.clone());
        let Some(root) = self.root.clone() else {
            self.files.clear();
            return;
        };
        let marks = match &self.git {
            Some(Ok(s)) => marks(s),
            _ => Marks::default(),
        };
        let open = self.expanded.get(&root).cloned().unwrap_or_default();
        self.files = build_tree(&root, &open, &marks);
        if let Some(cur) = current
            && let Some(i) = self.files.iter().position(|e| e.rel == cur)
        {
            self.files_cursor = i;
        }
        self.files_cursor = self.files_cursor.min(self.files.len().saturating_sub(1));
    }

    /// Open or close the folder under the cursor. Returns false for files.
    pub fn toggle_dir(&mut self) -> bool {
        let (Some(root), Some(e)) = (self.root.clone(), self.files.get(self.files_cursor)) else { return false };
        if !e.is_dir {
            return false;
        }
        let rel = e.rel.clone();
        let open = self.expanded.entry(root).or_default();
        if !open.remove(&rel) {
            open.insert(rel);
        }
        self.rebuild();
        true
    }

    /// Close the folder holding the cursor (or the folder under it).
    pub fn collapse(&mut self) {
        let (Some(root), Some(e)) = (self.root.clone(), self.files.get(self.files_cursor)) else { return };
        let target = if e.is_dir && e.expanded { Some(e.rel.clone()) } else { e.rel.parent().map(Path::to_path_buf) };
        let Some(target) = target.filter(|t| !t.as_os_str().is_empty()) else { return };
        if let Some(open) = self.expanded.get_mut(&root) {
            open.remove(&target);
        }
        self.rebuild();
        if let Some(i) = self.files.iter().position(|e| e.rel == target) {
            self.files_cursor = i;
        }
    }

    pub fn selected_file(&self) -> Option<&FileEntry> {
        self.files.get(self.files_cursor)
    }

    pub fn selected_change(&self) -> Option<&ChangeEntry> {
        self.changes().get(self.changes_cursor)
    }
}

#[derive(Debug, Default)]
pub struct Marks {
    paths: HashMap<PathBuf, GitMark>,
    ignored: Vec<String>,
}

impl Marks {
    fn get(&self, rel: &Path, is_dir: bool) -> Option<GitMark> {
        if let Some(m) = self.paths.get(rel) {
            return Some(*m);
        }
        let s = rel.to_string_lossy();
        let ignored = self.ignored.iter().any(|i| match i.strip_suffix('/') {
            Some(dir) => s == dir || s.starts_with(i.as_str()),
            None => *i == s || (is_dir && i.starts_with(&format!("{s}/"))),
        });
        ignored.then_some(GitMark::Ignored)
    }
}

/// Marks for files and, aggregated, for their folders: a folder holding
/// any tracked change is Modified, one holding only new files Untracked.
pub fn marks(status: &GitStatus) -> Marks {
    let mut paths: HashMap<PathBuf, GitMark> = HashMap::new();
    for c in &status.changes {
        let p = PathBuf::from(&c.path);
        let prev = paths.get(&p).copied();
        // A file staged and also modified shows the worktree state.
        if prev.is_none() || c.section != ChangeSection::Staged {
            paths.insert(p.clone(), c.mark);
        }
        let dir_mark = if c.mark == GitMark::Untracked { GitMark::Untracked } else { GitMark::Modified };
        for a in p.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()) {
            let m = paths.entry(a.to_path_buf()).or_insert(dir_mark);
            if dir_mark == GitMark::Modified {
                *m = GitMark::Modified;
            }
        }
    }
    Marks { paths, ignored: status.ignored.clone() }
}

/// Flattened tree of `root`: folders first, `.git` hidden, `open` folders
/// expanded.
pub fn build_tree(root: &Path, open: &HashSet<PathBuf>, marks: &Marks) -> Vec<FileEntry> {
    let mut out = Vec::new();
    walk(root, Path::new(""), 0, open, marks, &mut out);
    out
}

fn walk(root: &Path, rel: &Path, depth: usize, open: &HashSet<PathBuf>, marks: &Marks, out: &mut Vec<FileEntry>) {
    let Ok(read) = std::fs::read_dir(root.join(rel)) else { return };
    let mut entries: Vec<(String, bool)> = read
        .filter_map(Result::ok)
        .take(MAX_DIR_ENTRIES)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                return None;
            }
            // Follow symlinks for the folder test; broken links are files.
            let is_dir = std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false);
            Some((name, is_dir))
        })
        .collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    for (name, is_dir) in entries {
        let child = rel.join(&name);
        let expanded = is_dir && open.contains(&child);
        out.push(FileEntry { depth, git: marks.get(&child, is_dir), name, rel: child.clone(), is_dir, expanded });
        if expanded {
            walk(root, &child, depth + 1, open, marks, out);
        }
    }
}

// ── parsing git output ───────────────────────────────────────────────────

/// Parse `git status --porcelain=v1 -z --branch`.
pub fn parse_status(text: &str) -> GitStatus {
    let mut s = GitStatus::default();
    let mut fields = text.split('\0').filter(|f| !f.is_empty());
    while let Some(f) = fields.next() {
        if let Some(head) = f.strip_prefix("## ") {
            parse_branch(head, &mut s);
            continue;
        }
        if f.len() < 4 {
            continue;
        }
        let (x, y) = (f.as_bytes()[0] as char, f.as_bytes()[1] as char);
        let path = f[3..].to_string();
        let orig = if matches!(x, 'R' | 'C') { fields.next().map(str::to_string) } else { None };
        let entry = |section, mark, orig: Option<String>| ChangeEntry {
            section,
            path: path.clone(),
            orig,
            mark,
            added: None,
            removed: None,
        };
        let conflict = x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D');
        if conflict {
            s.changes.push(entry(ChangeSection::Conflicts, GitMark::Conflict, None));
        } else if x == '?' {
            s.changes.push(entry(ChangeSection::Untracked, GitMark::Untracked, None));
        } else if x == '!' {
            s.ignored.push(path.clone());
        } else {
            if let Some(m) = mark(x) {
                s.changes.push(entry(ChangeSection::Staged, m, orig));
            }
            if let Some(m) = mark(y) {
                s.changes.push(entry(ChangeSection::Unstaged, m, None));
            }
        }
    }
    s.changes.sort_by(|a, b| a.section.cmp(&b.section).then_with(|| a.path.cmp(&b.path)));
    s
}

fn mark(c: char) -> Option<GitMark> {
    match c {
        'M' | 'T' => Some(GitMark::Modified),
        'A' => Some(GitMark::Added),
        'D' => Some(GitMark::Deleted),
        'R' | 'C' => Some(GitMark::Renamed),
        _ => None,
    }
}

/// `dev...origin/dev [ahead 3, behind 1]`, `No commits yet on main`,
/// `HEAD (no branch)`.
fn parse_branch(head: &str, s: &mut GitStatus) {
    let head = head.strip_prefix("No commits yet on ").or_else(|| head.strip_prefix("Initial commit on ")).unwrap_or(head);
    let (names, counts) = match head.split_once(" [") {
        Some((n, c)) => (n, c.trim_end_matches(']')),
        None => (head, ""),
    };
    match names.split_once("...") {
        Some((b, u)) => {
            s.branch = b.to_string();
            s.upstream = Some(u.to_string());
        }
        None => s.branch = names.to_string(),
    }
    for part in counts.split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            s.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            s.behind = n.parse().unwrap_or(0);
        }
    }
}

/// Parse `git diff --numstat -z` into path → (added, removed); binary
/// files give None.
pub fn parse_numstat(text: &str) -> HashMap<String, Option<(u32, u32)>> {
    let mut out = HashMap::new();
    let mut fields = text.split('\0');
    while let Some(f) = fields.next() {
        let mut parts = f.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
        // Renames: empty path, then old and new names as their own fields.
        let path = if path.is_empty() {
            let _old = fields.next();
            match fields.next() {
                Some(new) => new.to_string(),
                None => continue,
            }
        } else {
            path.to_string()
        };
        let counts = a.parse().ok().zip(r.parse().ok());
        out.insert(path, counts);
    }
    out
}

pub fn apply_numstat(s: &mut GitStatus, section: ChangeSection, stats: &HashMap<String, Option<(u32, u32)>>) {
    for c in s.changes.iter_mut().filter(|c| c.section == section) {
        if let Some(Some((a, r))) = stats.get(&c.path) {
            c.added = Some(*a);
            c.removed = Some(*r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn parses_status_sections_and_branch() {
        let text = "## dev...origin/dev [ahead 3, behind 1]\0M  src/a.rs\0MM src/b.rs\0 D old.rs\0R  new.rs\0prev.rs\0?? src/cart/mod.rs\0UU merge.rs\0!! target/\0A  added.rs\0";
        let s = parse_status(text);
        assert_eq!((s.branch.as_str(), s.upstream.as_deref(), s.ahead, s.behind), ("dev", Some("origin/dev"), 3, 1));
        let got: Vec<_> = s.changes.iter().map(|c| (c.section, c.path.as_str(), c.mark)).collect();
        use ChangeSection as S;
        use GitMark as M;
        assert_eq!(
            got,
            [
                (S::Conflicts, "merge.rs", M::Conflict),
                (S::Staged, "added.rs", M::Added),
                (S::Staged, "new.rs", M::Renamed),
                (S::Staged, "src/a.rs", M::Modified),
                (S::Staged, "src/b.rs", M::Modified),
                (S::Unstaged, "old.rs", M::Deleted),
                (S::Unstaged, "src/b.rs", M::Modified),
                (S::Untracked, "src/cart/mod.rs", M::Untracked),
            ]
        );
        assert_eq!(s.changes[2].orig.as_deref(), Some("prev.rs"));
        assert_eq!(s.ignored, ["target/"]);
    }

    #[test]
    fn parses_unusual_branch_headers() {
        assert_eq!(parse_status("## No commits yet on main\0").branch, "main");
        assert_eq!(parse_status("## HEAD (no branch)\0").branch, "HEAD (no branch)");
        let s = parse_status("## feat/x...origin/feat/x [behind 2]\0");
        assert_eq!((s.ahead, s.behind), (0, 2));
        assert_eq!(parse_status("## solo\0").upstream, None);
    }

    #[test]
    fn parses_numstat_with_binary_and_renames() {
        let n = parse_numstat("3\t1\tsrc/a.rs\0-\t-\timg.png\0");
        assert_eq!(n["src/a.rs"], Some((3, 1)));
        assert_eq!(n["img.png"], None);
        let r = parse_numstat("2\t0\t\0old.rs\0new.rs\0");
        assert_eq!(r["new.rs"], Some((2, 0)));
        let mut s = parse_status("MM src/a.rs\0");
        apply_numstat(&mut s, ChangeSection::Unstaged, &n);
        assert_eq!((s.changes[0].added, s.changes[1].added), (None, Some(3)));
    }

    #[test]
    fn folder_marks_aggregate() {
        let s = parse_status("?? src/cart/mod.rs\0 M src/routes/mod.rs\0?? docs/new.md\0!! target/\0!! .env\0");
        let m = marks(&s);
        assert_eq!(m.get(Path::new("src"), true), Some(GitMark::Modified));
        assert_eq!(m.get(Path::new("src/cart"), true), Some(GitMark::Untracked));
        assert_eq!(m.get(Path::new("docs"), true), Some(GitMark::Untracked));
        assert_eq!(m.get(Path::new("target"), true), Some(GitMark::Ignored));
        assert_eq!(m.get(Path::new("target/debug/x"), false), Some(GitMark::Ignored));
        assert_eq!(m.get(Path::new(".env"), false), Some(GitMark::Ignored));
        assert_eq!(m.get(Path::new("README.md"), false), None);
    }

    fn tree_fixture() -> TempDir {
        let d = TempDir::new();
        for dir in [".git/objects", "src/cart", "target/debug", "Zeta"] {
            std::fs::create_dir_all(d.0.join(dir)).unwrap();
        }
        for f in ["src/main.rs", "src/cart/mod.rs", "README.md", "b.txt", "target/debug/x"] {
            std::fs::write(d.0.join(f), "x").unwrap();
        }
        d
    }

    #[test]
    fn tree_lists_folders_first_and_hides_git() {
        let d = tree_fixture();
        let names = |p: &SidePanel| p.files.iter().map(|e| format!("{}{}", "  ".repeat(e.depth), e.name)).collect::<Vec<_>>();
        let mut p = SidePanel::default();
        p.set_root(&d.0);
        assert_eq!(names(&p), ["src", "target", "Zeta", "b.txt", "README.md"]);

        assert!(p.toggle_dir()); // open src
        assert_eq!(names(&p), ["src", "  cart", "  main.rs", "target", "Zeta", "b.txt", "README.md"]);
        p.move_cursor(1);
        p.toggle_dir(); // open src/cart
        p.move_cursor(1);
        assert_eq!(p.selected_file().unwrap().rel, PathBuf::from("src/cart/mod.rs"));
        assert!(!p.toggle_dir(), "files do not toggle");
        p.collapse(); // closes src/cart, cursor on it
        assert_eq!(p.selected_file().unwrap().rel, PathBuf::from("src/cart"));
        p.collapse(); // cart is closed: closes its parent
        assert_eq!(p.selected_file().unwrap().rel, PathBuf::from("src"));
        assert_eq!(p.files.len(), 5);
    }

    #[test]
    fn git_data_marks_tree_and_keeps_cursors() {
        let d = tree_fixture();
        let mut p = SidePanel::default();
        p.set_root(&d.0);
        p.move_cursor(4); // README.md
        let status = parse_status(" M README.md\0?? src/cart/mod.rs\0!! target/\0");
        p.set_git(Path::new("/otro"), Ok(status.clone()));
        assert!(p.git.is_none(), "ignored: other root");
        p.set_git(&d.0, Ok(status));
        assert_eq!(p.selected_file().unwrap().name, "README.md");
        let mark = |n: &str| p.files.iter().find(|e| e.name == n).unwrap().git;
        assert_eq!(mark("README.md"), Some(GitMark::Modified));
        assert_eq!(mark("src"), Some(GitMark::Untracked));
        assert_eq!(mark("target"), Some(GitMark::Ignored));

        p.view = SideView::Changes;
        p.move_cursor(1);
        assert_eq!(p.selected_change().unwrap().path, "src/cart/mod.rs");
        // A new change sorts before it: the cursor follows the same entry.
        p.set_git(&d.0, Ok(parse_status(" M README.md\0 M b.txt\0?? src/cart/mod.rs\0")));
        assert_eq!(p.selected_change().unwrap().path, "src/cart/mod.rs");
        p.set_git(&d.0, Ok(parse_status("")));
        assert_eq!(p.changes_cursor, 0);
        assert!(p.selected_change().is_none());

        p.set_root(Path::new("/otro"));
        assert!(p.git.is_none() && p.files.is_empty());
    }
}
