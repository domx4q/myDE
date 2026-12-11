//! What some language servers do not find out on their own: gopls does not watch the files it has
//! not open, rust-analyzer looks for `Cargo.toml` only in the project folder and one level below.

use myde_lsp::protocol::path_to_uri;
use myde_lsp::serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime};

/// Pause between two looks at the project (longer where a look takes long).
const PAUSE: Duration = Duration::from_secs(3);
/// Projects with more files are not watched.
const MAX_FILES: usize = 20_000;

type Files = HashMap<PathBuf, (Option<SystemTime>, u64)>;

/// Looks for changed Go files in a thread, for `workspace/didChangeWatchedFiles`.
#[derive(Default)]
pub(crate) struct Watch {
    next: Option<Instant>,
    running: Option<Receiver<(Option<Files>, Duration)>>,
    /// State at the last look; none before the first (the server read the files itself then).
    last: Option<Files>,
}

impl Watch {
    /// The changes since the last look, when a look has just ended; starts the next one when due.
    pub(crate) fn tick(&mut self, root: &Path, now: Instant) -> Vec<Value> {
        let mut changes = Vec::new();
        if let Some((files, took)) = self.running.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.running = None;
            self.next = Some(now + PAUSE.max(took * 20));
            if let (Some(old), Some(new)) = (&self.last, &files) {
                changes = diff(old, new);
            }
            self.last = files;
        }
        if self.running.is_none() && self.next.is_none_or(|t| now >= t) {
            let (tx, rx) = mpsc::channel();
            let root = root.to_path_buf();
            std::thread::spawn(move || {
                let start = Instant::now();
                let _ = tx.send((scan(&root), start.elapsed()));
            });
            self.running = Some(rx);
        }
        changes
    }
}

/// `None`: too many files (those beyond the limit would look deleted).
fn scan(root: &Path) -> Option<Files> {
    let list = myde_core::project::list_files(root, MAX_FILES);
    let go = |p: &Path| {
        p.extension().is_some_and(|e| e == "go") || ["go.mod", "go.sum", "go.work"].iter().any(|n| p.ends_with(n))
    };
    let stat = |p: PathBuf| {
        let p = root.join(p);
        let m = std::fs::metadata(&p).ok()?;
        Some((p, (m.modified().ok(), m.len())))
    };
    (!list.truncated).then(|| list.files.into_iter().filter(|p| go(p)).filter_map(stat).collect())
}

fn diff(old: &Files, new: &Files) -> Vec<Value> {
    let change = |p: &Path, kind: u32| json!({"uri": path_to_uri(p), "type": kind});
    let mut out = Vec::new();
    for (p, state) in new {
        match old.get(p) {
            None => out.push(change(p, 1)),
            Some(s) if s != state => out.push(change(p, 2)),
            _ => {}
        }
    }
    out.extend(old.keys().filter(|p| !new.contains_key(*p)).map(|p| change(p, 3)));
    out
}

/// The Rust files seen so far that rust-analyzer would not find a project for. Only grows: closing
/// a file is no reason to load everything again.
#[derive(Default)]
pub(crate) struct RustProjects {
    seen: Vec<PathBuf>,
    linked: Vec<PathBuf>,
    detached: Vec<PathBuf>,
}

impl RustProjects {
    /// Takes in an open file; true when the server has to be told of something new. Files outside
    /// the project (the standard library after Ctrl+B) belong to a project already loaded.
    pub(crate) fn add(&mut self, root: &Path, file: &Path) -> bool {
        if self.seen.iter().any(|p| p == file) {
            return false;
        }
        self.seen.push(file.to_path_buf());
        let has_manifest = |d: &Path| d.join("Cargo.toml").is_file();
        if !file.starts_with(root) || root.ancestors().any(has_manifest) {
            return false;
        }
        let inside = file.ancestors().skip(1).take_while(|d| *d != root);
        let found: Vec<PathBuf> = inside.filter(|d| has_manifest(d)).map(|d| d.join("Cargo.toml")).collect();
        let workspace = |m: &&PathBuf| {
            std::fs::read_to_string(m).is_ok_and(|t| t.lines().any(|l| l.trim_start().starts_with("[workspace")))
        };
        let (list, entry) = match found.iter().find(workspace).or(found.first()) {
            None => (&mut self.detached, file.to_path_buf()),
            // One level below the root: rust-analyzer finds it.
            Some(m) if m.ancestors().nth(2) == Some(root) => return false,
            Some(m) => (&mut self.linked, m.clone()),
        };
        let new = !list.contains(&entry);
        if new {
            list.push(entry);
        }
        new
    }

    pub(crate) fn options(&self, root: &Path) -> Option<Value> {
        if self.linked.is_empty() && self.detached.is_empty() {
            return None;
        }
        let mut linked = self.linked.clone();
        // With these options it does not look for projects: name those it would have found.
        let dirs = std::fs::read_dir(root).into_iter().flatten().flatten();
        linked.extend(dirs.map(|d| d.path().join("Cargo.toml")).filter(|m| m.is_file()));
        // Paths go in as strings: `json!` of a path that is no UTF-8 panics (such ones stay out).
        let strs = |v: &[PathBuf]| v.iter().filter_map(|p| p.to_str().map(str::to_string)).collect::<Vec<_>>();
        Some(json!({"linkedProjects": strs(&linked), "detachedFiles": strs(&self.detached)}))
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    /// A Rust file (and a project) below a folder whose name is no UTF-8: the server's options
    /// leave them out instead of panicking in `json!` (which would repeat on every start).
    #[test]
    fn rust_options_skip_paths_that_are_no_utf8() {
        let root = std::env::temp_dir().join(format!("myde-qa7-ra-{}", std::process::id()));
        let odd = root.join(std::ffi::OsStr::from_bytes(b"x\xff"));
        std::fs::create_dir_all(odd.join("sub/src")).unwrap();
        std::fs::write(odd.join("a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(odd.join("sub/Cargo.toml"), "[package]\n").unwrap();
        std::fs::write(odd.join("sub/src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::create_dir_all(root.join("ok")).unwrap();
        std::fs::write(root.join("ok/b.rs"), "fn main() {}\n").unwrap();
        let mut p = RustProjects::default();
        assert!(p.add(&root, &odd.join("a.rs")));
        assert!(p.add(&root, &odd.join("sub/src/main.rs")));
        assert!(p.add(&root, &root.join("ok/b.rs")));
        let o = p.options(&root).unwrap();
        assert_eq!(o["detachedFiles"], json!([root.join("ok/b.rs").to_str().unwrap()]));
        assert_eq!(o["linkedProjects"], json!([]));
        let _ = std::fs::remove_dir_all(&root);
    }
}
