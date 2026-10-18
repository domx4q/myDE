//! Project tree: the entries of the expanded folders, read on demand (`read_dir`, no symlinks followed).

use crate::project::{Ignore, MAX_FILES, skipped_dir};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relative to the root; empty for the root row.
    pub rel: PathBuf,
    pub name: String,
    pub depth: usize,
    pub dir: bool,
    pub expanded: bool,
    /// Hidden, build output or ignored by `.gitignore`.
    pub dimmed: bool,
}

#[derive(Debug)]
pub struct FileTree {
    pub root: PathBuf,
    pub rows: Vec<Entry>,
    /// More than `MAX_FILES` rows.
    pub truncated: bool,
    expanded: HashSet<PathBuf>,
}

impl FileTree {
    pub fn new(root: PathBuf) -> Self {
        let mut t = FileTree { root, rows: Vec::new(), truncated: false, expanded: HashSet::new() };
        t.refresh();
        t
    }

    /// Re-reads the expanded folders; folders that vanished are forgotten.
    pub fn refresh(&mut self) {
        let name =
            self.root.file_name().map_or_else(|| self.root.display().to_string(), |n| n.to_string_lossy().into_owned());
        let mut rows = vec![Entry { rel: PathBuf::new(), name, depth: 0, dir: true, expanded: true, dimmed: false }];
        self.truncated = false;
        let mut ignore = Ignore::default();
        self.walk(Path::new(""), 1, false, &mut ignore, &mut rows);
        let present: HashSet<&PathBuf> = rows.iter().filter(|e| e.dir).map(|e| &e.rel).collect();
        self.expanded.retain(|p| present.contains(p));
        self.rows = rows;
    }

    fn walk(&mut self, rel: &Path, depth: usize, dimmed: bool, ignore: &mut Ignore, out: &mut Vec<Entry>) {
        let dir = self.root.join(rel);
        if let Ok(text) = std::fs::read_to_string(dir.join(".gitignore")) {
            ignore.add(rel, &text);
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        // (shown name, raw name, folder): the path keeps the raw bytes, only the label is lossy.
        let mut entries: Vec<(String, std::ffi::OsString, bool)> = rd
            .flatten()
            .filter_map(|e| {
                let raw = e.file_name();
                Some((raw.to_string_lossy().into_owned(), raw, e.file_type().ok()?.is_dir()))
            })
            .filter(|(n, _, _)| n != ".git")
            .collect();
        entries.sort_by(|a, b| {
            b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())).then_with(|| a.1.cmp(&b.1))
        });
        for (name, raw, is_dir) in entries {
            if out.len() > MAX_FILES {
                self.truncated = true;
                return;
            }
            let child = rel.join(&raw);
            let dim =
                dimmed || name.starts_with('.') || (is_dir && skipped_dir(&name)) || ignore.ignored(&child, is_dir);
            let open = is_dir && self.expanded.contains(&child);
            out.push(Entry { rel: child.clone(), name, depth, dir: is_dir, expanded: open, dimmed: dim });
            if open && depth < MAX_DEPTH {
                self.walk(&child, depth + 1, dim, ignore, out);
            }
        }
    }

    pub fn set_expanded(&mut self, rel: &Path, open: bool) {
        if rel.as_os_str().is_empty() || !self.index_of(rel).is_some_and(|i| self.rows[i].dir) {
            return;
        }
        if open {
            self.expanded.insert(rel.to_path_buf());
        } else {
            self.expanded.retain(|p| !p.starts_with(rel));
        }
        self.refresh();
    }

    /// Expands every folder above `rel`.
    pub fn reveal(&mut self, rel: &Path) {
        for a in rel.ancestors().skip(1) {
            if !a.as_os_str().is_empty() {
                self.expanded.insert(a.to_path_buf());
            }
        }
        self.refresh();
    }

    pub fn index_of(&self, rel: &Path) -> Option<usize> {
        self.rows.iter().position(|e| e.rel == rel)
    }

    pub fn parent_index(&self, i: usize) -> Option<usize> {
        let d = self.rows.get(i)?.depth;
        self.rows[..i].iter().rposition(|e| e.depth + 1 == d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-tree-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "x").unwrap();
    }

    fn names(t: &FileTree) -> Vec<String> {
        t.rows
            .iter()
            .map(|e| format!("{}{}{}", "  ".repeat(e.depth), e.name, if e.dimmed { " ~" } else { "" }))
            .collect()
    }

    #[test]
    fn folders_first_case_insensitive_dims_ignored_and_hides_git() {
        let d = tmp("order");
        for f in ["b.c", "A.h", "src/x.c", "build/o", ".git/HEAD", ".clang-format", "z.log", "Docs/r.md"] {
            touch(&d, f);
        }
        fs::write(d.join(".gitignore"), "*.log\n").unwrap();
        let t = FileTree::new(d.clone());
        let root = d.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            names(&t),
            vec![
                root,
                "  build ~".into(),
                "  Docs".into(),
                "  src".into(),
                "  .clang-format ~".into(),
                "  .gitignore ~".into(),
                "  A.h".into(),
                "  b.c".into(),
                "  z.log ~".into()
            ]
        );
        assert!(t.rows[0].expanded && t.rows[0].dir);
    }

    #[test]
    fn expanded_folders_list_children_and_survive_refresh() {
        let d = tmp("expand");
        touch(&d, "src/util/u.c");
        touch(&d, "src/m.c");
        let mut t = FileTree::new(d.clone());
        t.set_expanded(Path::new("src"), true);
        let i = t.index_of(Path::new("src/m.c")).unwrap();
        assert_eq!((t.rows[i].depth, t.parent_index(i)), (2, t.index_of(Path::new("src"))));
        touch(&d, "src/n.c");
        t.refresh();
        assert!(t.index_of(Path::new("src/n.c")).is_some());
        t.set_expanded(Path::new("src"), false);
        assert!(t.index_of(Path::new("src/m.c")).is_none());
    }

    #[test]
    fn reveal_expands_the_ancestors() {
        let d = tmp("reveal");
        touch(&d, "a/b/c/deep.c");
        let mut t = FileTree::new(d.clone());
        t.reveal(Path::new("a/b/c/deep.c"));
        let i = t.index_of(Path::new("a/b/c/deep.c")).unwrap();
        assert_eq!(t.rows[i].depth, 4);
    }

    #[test]
    fn vanished_folders_and_symlinks() {
        let d = tmp("vanish");
        touch(&d, "gone/x.c");
        std::os::unix::fs::symlink(&d, d.join("loop")).unwrap();
        let mut t = FileTree::new(d.clone());
        t.set_expanded(Path::new("gone"), true);
        fs::remove_dir_all(d.join("gone")).unwrap();
        t.refresh();
        assert!(t.index_of(Path::new("gone")).is_none());
        let l = t.index_of(Path::new("loop")).unwrap();
        assert!(!t.rows[l].dir, "symlinks are never expanded");
        t.set_expanded(Path::new("loop"), true);
        assert_eq!(t.rows.len(), 2);
    }

    #[test]
    fn non_utf8_names_keep_their_real_path() {
        // Shown lossy, but delete/rename/open must reach the real file (not a U+FFFD look-alike).
        use std::os::unix::ffi::OsStrExt;
        let d = tmp("bytes");
        fs::write(d.join(std::ffi::OsStr::from_bytes(b"caf\xe9.c")), "x").unwrap();
        let t = FileTree::new(d.clone());
        let row = t.rows.iter().find(|e| e.name.starts_with("caf")).unwrap();
        assert!(d.join(&row.rel).exists(), "{:?}", row.rel);
    }

    #[test]
    fn names_with_spaces_and_umlauts() {
        let d = tmp("names");
        touch(&d, "Übung 2/a b.c");
        touch(&d, "über.c");
        let mut t = FileTree::new(d.clone());
        t.set_expanded(Path::new("Übung 2"), true);
        assert!(t.index_of(Path::new("Übung 2/a b.c")).is_some());
        assert!(t.index_of(Path::new("über.c")).is_some());
    }
}
