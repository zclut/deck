//! Commit history of the right panel: HEAD's commits, newest first, read a
//! page at a time as the cursor nears the end; Enter on a commit shows the
//! files it changed. Git runs in `main` (via `scm::log` / `commit_files`):
//! it asks `want` / `want_files` what to read and hands back the answers.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Commits read per page.
pub const PAGE: usize = 50;
/// Read the next page when the cursor is this close to the end.
const AHEAD: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    pub path: String,
    /// Old name of a rename.
    pub orig: Option<String>,
    /// A, M, D or R.
    pub mark: char,
    /// None for binary files.
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub subject: String,
    pub author: String,
    /// Relative date ("2 hours ago").
    pub date: String,
    pub refs: Vec<String>,
    pub expanded: bool,
    /// None until read; Err if it could not be.
    pub files: Option<Result<Vec<CommitFile>, String>>,
    /// Being read.
    pub loading: bool,
}

/// A line of the list the cursor can stop on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistRow {
    Commit(usize),
    /// (commit, file)
    File(usize, usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    /// Repository the list belongs to.
    pub root: Option<PathBuf>,
    pub commits: Vec<Commit>,
    pub cursor: usize,
    /// A page is being read.
    pub loading: bool,
    /// No more commits to read.
    pub done: bool,
    pub error: Option<String>,
}

impl History {
    /// Forget the list (another workspace, or HEAD moved): read again.
    pub fn reset(&mut self, root: Option<&Path>) {
        *self = History { root: root.map(Path::to_path_buf), ..History::default() };
    }

    pub fn rows(&self) -> Vec<HistRow> {
        let mut out = Vec::new();
        for (i, c) in self.commits.iter().enumerate() {
            out.push(HistRow::Commit(i));
            if c.expanded
                && let Some(Ok(files)) = &c.files
            {
                out.extend((0..files.len()).map(|f| HistRow::File(i, f)));
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.rows().len()
    }

    pub fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }

    pub fn selected(&self) -> Option<HistRow> {
        self.rows().get(self.cursor).copied()
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let n = self.len();
        if n > 0 {
            self.cursor = (self.cursor as isize + delta).clamp(0, n as isize - 1) as usize;
        }
    }

    /// The next page to read for `root` (and marks it as being read), if
    /// the list is empty or the cursor nears its end.
    pub fn want(&mut self, root: &Path) -> Option<(PathBuf, usize)> {
        if self.root.as_deref() != Some(root) {
            self.reset(Some(root));
        }
        if self.loading || self.done || self.error.is_some() {
            return None;
        }
        if !self.commits.is_empty() && self.cursor + AHEAD < self.len() {
            return None;
        }
        self.loading = true;
        Some((root.to_path_buf(), self.commits.len()))
    }

    /// A page arrived: `skip` is where it starts (`scm::log`'s JSON).
    pub fn loaded(&mut self, root: &Path, skip: usize, result: Result<Value, String>) {
        if self.root.as_deref() != Some(root) || skip != self.commits.len() {
            return;
        }
        self.loading = false;
        match result {
            Err(e) => self.error = Some(e),
            Ok(v) => {
                let page = parse_log(&v);
                self.done = page.len() < PAGE;
                self.commits.extend(page);
            }
        }
    }

    /// Commit files to read (and marks them as being read).
    pub fn want_files(&mut self) -> Option<(PathBuf, String)> {
        let root = self.root.clone()?;
        let c = self.commits.iter_mut().find(|c| c.expanded && c.files.is_none() && !c.loading)?;
        c.loading = true;
        Some((root, c.hash.clone()))
    }

    pub fn files_loaded(&mut self, root: &Path, hash: &str, result: Result<Value, String>) {
        if self.root.as_deref() != Some(root) {
            return;
        }
        if let Some(c) = self.commits.iter_mut().find(|c| c.hash == hash) {
            c.loading = false;
            c.files = Some(result.map(|v| parse_files(&v)));
        }
    }

    /// Enter on a commit: show or hide its files. On a file: the commit
    /// and the file to show the diff of.
    pub fn activate(&mut self) -> Option<(Commit, CommitFile)> {
        match self.selected()? {
            HistRow::Commit(i) => {
                let c = &mut self.commits[i];
                c.expanded = !c.expanded;
                None
            }
            HistRow::File(i, f) => {
                let c = &self.commits[i];
                let file = c.files.as_ref()?.as_ref().ok()?.get(f)?.clone();
                Some((c.clone(), file))
            }
        }
    }

    /// ← on a file or an open commit: fold it, cursor on the commit.
    pub fn collapse(&mut self) {
        let i = match self.selected() {
            Some(HistRow::Commit(i) | HistRow::File(i, _)) => i,
            None => return,
        };
        self.commits[i].expanded = false;
        if let Some(at) = self.rows().iter().position(|r| *r == HistRow::Commit(i)) {
            self.cursor = at;
        }
    }
}

fn parse_log(v: &Value) -> Vec<Commit> {
    let s = |c: &Value, k: &str| c[k].as_str().unwrap_or("").to_string();
    v.as_array()
        .into_iter()
        .flatten()
        .map(|c| Commit {
            hash: s(c, "hash"),
            short: s(c, "short"),
            subject: s(c, "subject"),
            author: s(c, "author"),
            date: s(c, "date"),
            refs: c["refs"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_string)).collect(),
            expanded: false,
            files: None,
            loading: false,
        })
        .collect()
}

fn parse_files(v: &Value) -> Vec<CommitFile> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|f| CommitFile {
            path: f["path"].as_str().unwrap_or("").to_string(),
            orig: f["orig"].as_str().map(str::to_string),
            mark: f["mark"].as_str().and_then(|m| m.chars().next()).unwrap_or('M'),
            added: f["added"].as_u64(),
            removed: f["removed"].as_u64(),
        })
        .collect()
}

/// Shell line that shows one file of a commit in the pager.
pub fn diff_command(hash: &str, file: &CommitFile) -> String {
    let q = crate::git::shell_quote;
    let paths = match &file.orig {
        Some(o) => format!("{} {}", q(o), q(&file.path)),
        None => q(&file.path),
    };
    format!("git show --color=always -M --format= {} -- {paths} | ${{DECK_PAGER:-less -R}}", q(hash))
}

// ── in the app ───────────────────────────────────────────────────────────

impl crate::app::App {
    /// Enter in the history view: fold/unfold a commit, or open the diff of
    /// one of its files in a tab (it closes itself, like other diffs).
    pub(crate) fn history_activate(&mut self) {
        let Some((c, f)) = self.side.history.activate() else { return };
        let launch = crate::model::Launch::ShellCommand { line: diff_command(&c.hash, &f), env: vec![] };
        let base = f.path.rsplit('/').next().unwrap_or(&f.path).to_string();
        let kind = crate::model::TabKind::Diff { file: PathBuf::from(format!("{}@{}", f.path, c.short)) };
        self.open_tab_named(kind, launch, Some(format!("Δ {base} @{}", c.short)));
    }

    /// The file under the history cursor (and whether that commit deleted it).
    pub(crate) fn history_selected_path(&self) -> Option<(PathBuf, bool)> {
        let h = &self.side.history;
        let HistRow::File(i, f) = h.selected()? else { return None };
        let file = h.commits[i].files.as_ref()?.as_ref().ok()?.get(f)?;
        Some((PathBuf::from(&file.path), file.mark == 'D'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(from: usize, n: usize) -> Value {
        json!((from..from + n)
            .map(|i| json!({"hash": format!("{i:040x}"), "short": format!("{i:07x}"), "subject": format!("c{i}"),
                "author": "ana", "date": "2 days ago", "refs": if i == 0 { json!(["HEAD -> main"]) } else { json!([]) }}))
            .collect::<Vec<_>>())
    }

    #[test]
    fn pages_load_as_the_cursor_nears_the_end() {
        let root = Path::new("/r");
        let mut h = History::default();
        assert_eq!(h.want(root), Some((root.to_path_buf(), 0)));
        assert_eq!(h.want(root), None, "already reading");
        h.loaded(root, 0, Ok(page(0, PAGE)));
        assert_eq!((h.commits.len(), h.done), (PAGE, false));
        assert_eq!(h.commits[0].refs, ["HEAD -> main"]);
        assert_eq!(h.want(root), None, "cursor far from the end");
        h.move_cursor(PAGE as isize - 5);
        assert_eq!(h.want(root), Some((root.to_path_buf(), PAGE)));
        // A stale answer (other skip) is ignored.
        h.loaded(root, 0, Ok(page(0, 3)));
        assert_eq!(h.commits.len(), PAGE);
        h.loaded(root, PAGE, Ok(page(PAGE, 7)));
        assert_eq!((h.commits.len(), h.done), (PAGE + 7, true));
        h.move_cursor(100);
        assert_eq!(h.want(root), None, "no more");
        assert_eq!(h.cursor, PAGE + 6);
        // Another workspace starts over.
        assert_eq!(h.want(Path::new("/otro")), Some((PathBuf::from("/otro"), 0)));
        assert!(h.commits.is_empty());
        // Answers for the old one are dropped.
        h.loaded(root, 0, Ok(page(0, 2)));
        assert!(h.commits.is_empty());
    }

    #[test]
    fn errors_stop_reading() {
        let root = Path::new("/r");
        let mut h = History::default();
        h.want(root);
        h.loaded(root, 0, Err("not a git repo".into()));
        assert_eq!(h.want(root), None);
        assert_eq!(h.error.as_deref(), Some("not a git repo"));
    }

    #[test]
    fn commits_expand_into_files_and_open_diffs() {
        let root = Path::new("/r");
        let mut h = History::default();
        h.want(root);
        h.loaded(root, 0, Ok(page(0, 3)));
        h.move_cursor(1);
        assert_eq!(h.activate(), None);
        assert!(h.commits[1].expanded);
        let (r, hash) = h.want_files().unwrap();
        assert_eq!((r.as_path(), hash.as_str()), (root, h.commits[1].hash.as_str()));
        assert_eq!(h.want_files(), None, "already reading");
        assert_eq!(h.len(), 3, "no files yet");
        let files = json!([
            {"path": "src/a.rs", "orig": null, "mark": "M", "added": 3, "removed": 1},
            {"path": "new.rs", "orig": "old.rs", "mark": "R", "added": 0, "removed": 0},
            {"path": "img.png", "orig": null, "mark": "A", "added": null, "removed": null}
        ]);
        h.files_loaded(root, &hash, Ok(files));
        assert_eq!(h.rows(), [HistRow::Commit(0), HistRow::Commit(1), HistRow::File(1, 0), HistRow::File(1, 1), HistRow::File(1, 2), HistRow::Commit(2)]);
        h.move_cursor(2);
        let (c, f) = h.activate().unwrap();
        assert_eq!((c.short.as_str(), f.path.as_str(), f.orig.as_deref(), f.mark), ("0000001", "new.rs", Some("old.rs"), 'R'));
        let cmd = diff_command(&c.hash, &f);
        assert!(cmd.starts_with(&format!("git show --color=always -M --format= '{}' -- 'old.rs' 'new.rs' |", c.hash)), "{cmd}");
        assert_eq!(h.commits[1].files.as_ref().unwrap().as_ref().unwrap()[2].added, None);
        // ← folds back to the commit.
        h.collapse();
        assert_eq!((h.cursor, h.len()), (1, 3));
    }

    #[test]
    fn reads_real_git_history() {
        let d = crate::testutil::TempDir::new();
        let r = d.0.join("r");
        std::fs::create_dir_all(&r).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git").arg("-C").arg(&r).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(r.join("a.txt"), "uno\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "primero"]);
        std::fs::write(r.join("a.txt"), "uno\ndos\n").unwrap();
        git(&["commit", "-qam", "segundo"]);
        let mut h = History::default();
        let (root, skip) = h.want(&r).unwrap();
        h.loaded(&r, skip, crate::scm::log(&root, skip, PAGE).map_err(|e| e.to_string()));
        assert_eq!(h.commits.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["segundo", "primero"]);
        assert!(h.done);
        h.activate();
        let (root, hash) = h.want_files().unwrap();
        h.files_loaded(&r, &hash, crate::scm::commit_files(&root, &hash).map_err(|e| e.to_string()));
        let f = &h.commits[0].files.as_ref().unwrap().as_ref().unwrap()[0];
        assert_eq!((f.path.as_str(), f.mark, f.added, f.removed), ("a.txt", 'M', Some(1), Some(0)));
    }
}
