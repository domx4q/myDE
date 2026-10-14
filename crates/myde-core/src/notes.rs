//! Notes: a folder plus notes embedded in the program; the folder wins (Spec 7.5).

use crate::notes_pack::{safe_rel, unpack};
use crate::tree::Entry;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// More notes than this are not listed (a mistaken folder must not freeze the window).
const MAX_NOTES: usize = 5000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// Relative path with `/`.
    pub rel: String,
    /// Only in the program, not in the folder.
    pub embedded: bool,
}

pub struct Notes {
    pub dir: PathBuf,
    /// Compressed notes; unpacked on first use (Spec 7.5), not at program start.
    blob: &'static [u8],
    unpacked: std::cell::OnceCell<Vec<(String, Vec<u8>)>>,
}

/// Entries with unsafe paths are dropped: they are written to disk on F4.
fn safe_only(mut files: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    files.retain(|(rel, _)| safe_rel(rel));
    files
}

impl Notes {
    pub fn new(dir: PathBuf, embedded: Vec<(String, Vec<u8>)>) -> Notes {
        Notes { dir, blob: &[], unpacked: std::cell::OnceCell::from(safe_only(embedded)) }
    }

    /// Notes from a zstd-compressed pack (see `decode_embedded`), unpacked when first needed.
    pub fn lazy(dir: PathBuf, blob: &'static [u8]) -> Notes {
        Notes { dir, blob, unpacked: std::cell::OnceCell::new() }
    }

    fn embedded(&self) -> &[(String, Vec<u8>)] {
        self.unpacked.get_or_init(|| safe_only(decode_embedded(self.blob)))
    }

    /// Whether the embedded notes were unpacked already.
    pub fn decoded(&self) -> bool {
        self.unpacked.get().is_some()
    }

    fn folder_files(&self) -> Vec<String> {
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || out.len() >= MAX_NOTES {
                    continue;
                }
                let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                match e.file_type() {
                    Ok(t) if t.is_dir() => walk(&e.path(), &child, out),
                    Ok(t) if t.is_file() => out.push(child),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, "", &mut out);
        out
    }

    pub fn list(&self) -> Vec<Note> {
        let mut all: BTreeMap<(String, String), Note> = BTreeMap::new();
        let key = |rel: &str| (rel.to_lowercase(), rel.to_string());
        // Folders starting with `.` (like the prepared PDF texts in `.text/`) are not notes.
        for (rel, _) in self.embedded().iter().filter(|(r, _)| !r.split('/').any(|c| c.starts_with('.'))) {
            all.insert(key(rel), Note { rel: rel.clone(), embedded: true });
        }
        for rel in self.folder_files() {
            all.insert(key(&rel), Note { rel, embedded: false });
        }
        all.into_values().take(MAX_NOTES).collect()
    }

    pub fn read(&self, rel: &str) -> Option<Vec<u8>> {
        if safe_rel(rel)
            && let Ok(data) = std::fs::read(self.path(rel))
        {
            return Some(data);
        }
        self.embedded().iter().find(|(r, _)| r == rel).map(|(_, d)| d.clone())
    }

    /// Text prepared for a PDF by `release.sh`: `.text/<rel>.txt`. A PDF in the folder only uses
    /// folder text at least as new as itself (replaced slides must not show old text); embedded
    /// text belongs to embedded PDFs only.
    pub fn prepared_text(&self, rel: &str) -> Option<String> {
        let text_rel = format!(".text/{rel}.txt");
        let pdf = self.path(rel);
        if !safe_rel(rel) {
            return None;
        }
        if pdf.is_file() {
            let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            let (pdf_time, text_time) = (mtime(&pdf)?, mtime(&self.path(&text_rel))?);
            return (text_time >= pdf_time)
                .then(|| std::fs::read(self.path(&text_rel)).ok())
                .flatten()
                .and_then(|b| String::from_utf8(b).ok());
        }
        let data = self.embedded().iter().find(|(r, _)| *r == text_rel).map(|(_, d)| d.clone())?;
        String::from_utf8(data).ok()
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    pub fn rel_of(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.dir).ok()?;
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let rel = parts.join("/");
        safe_rel(&rel).then_some(rel)
    }

    pub fn is_embedded(&self, rel: &str) -> bool {
        self.embedded().iter().any(|(r, _)| r == rel)
    }

    /// Embedded notes, without the prepared PDF texts.
    pub fn embedded_count(&self) -> usize {
        self.embedded().iter().filter(|(r, _)| !r.split('/').any(|c| c.starts_with('.'))).count()
    }

    pub fn folder_count(&self) -> usize {
        self.folder_files().len()
    }
}

/// zstd-compressed pack (see `notes_pack`); anything broken gives no notes.
pub fn decode_embedded(blob: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;
    if blob.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let ok = ruzstd::decoding::StreamingDecoder::new(blob).is_ok_and(|mut d| d.read_to_end(&mut out).is_ok());
    if ok { unpack(&out).unwrap_or_default() } else { Vec::new() }
}

/// Tree rows: folders (from the paths) first, then files; children of collapsed folders hidden.
pub fn tree_rows(notes: &[Note], expanded: &HashSet<String>) -> Vec<Entry> {
    #[derive(Default)]
    struct Dir {
        dirs: BTreeMap<(String, String), Dir>,
        files: Vec<(String, String, bool)>,
    }
    let mut root = Dir::default();
    for n in notes {
        let parts: Vec<&str> = n.rel.split('/').collect();
        let (file, dirs) = parts.split_last().expect("split gives one part");
        let mut d = &mut root;
        for p in dirs {
            d = d.dirs.entry((p.to_lowercase(), p.to_string())).or_default();
        }
        d.files.push((file.to_lowercase(), n.rel.clone(), n.embedded));
    }
    fn emit(d: &Dir, prefix: &str, depth: usize, expanded: &HashSet<String>, out: &mut Vec<Entry>) {
        for ((_, name), sub) in &d.dirs {
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let open = expanded.contains(&rel);
            out.push(Entry {
                rel: PathBuf::from(&rel),
                name: name.clone(),
                depth,
                dir: true,
                expanded: open,
                dimmed: false,
            });
            if open {
                emit(sub, &rel, depth + 1, expanded, out);
            }
        }
        let mut files: Vec<&(String, String, bool)> = d.files.iter().collect();
        files.sort();
        for (_, rel, embedded) in files {
            let base = rel.rsplit('/').next().unwrap_or(rel);
            let name = if *embedded { format!("{base} (eingebettet)") } else { base.to_string() };
            out.push(Entry { rel: PathBuf::from(rel), name, depth, dir: false, expanded: false, dimmed: false });
        }
    }
    let mut out = Vec::new();
    emit(&root, "", 0, expanded, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-notes-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn f(p: &str, d: &str) -> (String, Vec<u8>) {
        (p.to_string(), d.as_bytes().to_vec())
    }

    #[test]
    fn folder_wins_over_embedded_and_hidden_files_are_skipped() {
        let d = tmp("merge");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.md"), "Ordner").unwrap();
        fs::write(d.join(".hidden.md"), "x").unwrap();
        fs::write(d.join("sub/b.c"), "int b;").unwrap();
        let n = Notes::new(d.clone(), vec![f("a.md", "eingebettet"), f("c.md", "C")]);
        let list: Vec<(String, bool)> = n.list().into_iter().map(|n| (n.rel, n.embedded)).collect();
        assert_eq!(list, [("a.md".into(), false), ("c.md".into(), true), ("sub/b.c".into(), false)]);
        assert_eq!(n.read("a.md").unwrap(), b"Ordner");
        assert_eq!(n.read("c.md").unwrap(), b"C");
        assert_eq!(n.read("fehlt.md"), None);
        assert_eq!((n.folder_count(), n.embedded_count()), (2, 2));
        assert_eq!(n.rel_of(&d.join("sub/b.c")).as_deref(), Some("sub/b.c"));
        assert_eq!(n.rel_of(Path::new("/elsewhere/x.md")), None);
        assert_eq!(n.path("sub/b.c"), d.join("sub/b.c"));
        let missing = Notes::new(d.join("gibt-es-nicht"), vec![]);
        assert!(missing.list().is_empty());
    }

    #[test]
    fn tree_rows_build_folders_from_paths() {
        let notes = [Note { rel: "x.md".into(), embedded: false }, Note { rel: "sub/b.c".into(), embedded: true }];
        let shown = |rows: Vec<crate::tree::Entry>| -> Vec<String> {
            rows.iter().map(|e| format!("{}{}{}", "  ".repeat(e.depth), e.name, if e.dir { "/" } else { "" })).collect()
        };
        assert_eq!(shown(tree_rows(&notes, &HashSet::new())), ["sub/", "x.md"]);
        let open: HashSet<String> = ["sub".to_string()].into();
        assert_eq!(shown(tree_rows(&notes, &open)), ["sub/", "  b.c (eingebettet)", "x.md"]);
        let rows = tree_rows(&notes, &open);
        assert_eq!(rows[1].rel, PathBuf::from("sub/b.c"));
        assert!(rows[0].expanded && rows[0].dir);
    }

    #[test]
    fn decode_embedded_round_trip_and_garbage() {
        let files = vec![f("a.md", "# A"), f("sub/b.c", "int b;")];
        let packed = crate::notes_pack::pack(&files);
        let blob = ruzstd::encoding::compress_to_vec(&packed[..], ruzstd::encoding::CompressionLevel::Fastest);
        assert_eq!(decode_embedded(&blob), files);
        assert!(decode_embedded(b"kein zstd").is_empty());
        assert!(decode_embedded(&[]).is_empty());
    }

    #[test]
    fn dot_folders_are_hidden_also_embedded() {
        let d = tmp("dots");
        fs::create_dir_all(d.join(".text")).unwrap();
        fs::write(d.join(".text/x.pdf.txt"), "x").unwrap();
        fs::write(d.join("x.pdf"), "%PDF").unwrap();
        let n = Notes::new(d, vec![f(".text/e.pdf.txt", "Text"), f("e.pdf", "%PDF"), f("sub/.git/x", "y")]);
        let rels: Vec<String> = n.list().into_iter().map(|n| n.rel).collect();
        assert_eq!(rels, ["e.pdf", "x.pdf"]);
    }

    #[test]
    fn prepared_text_is_found() {
        let d = tmp("prepared");
        fs::create_dir_all(d.join(".text/sub")).unwrap();
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/a.pdf"), "%PDF").unwrap();
        fs::write(d.join(".text/sub/a.pdf.txt"), "Ordnertext").unwrap();
        let n = Notes::new(d, vec![f(".text/e.pdf.txt", "Eingebettet")]);
        assert_eq!(n.prepared_text("sub/a.pdf").as_deref(), Some("Ordnertext"));
        assert_eq!(n.prepared_text("e.pdf").as_deref(), Some("Eingebettet"));
        assert_eq!(n.prepared_text("fehlt.pdf"), None);
    }

    #[test]
    fn stale_prepared_text_is_ignored() {
        let d = tmp("stale");
        fs::create_dir_all(d.join(".text")).unwrap();
        fs::write(d.join(".text/f.pdf.txt"), "alter Text").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        fs::File::options().write(true).open(d.join(".text/f.pdf.txt")).unwrap().set_modified(old).unwrap();
        fs::write(d.join("f.pdf"), "%PDF neu").unwrap();
        let n = Notes::new(d.clone(), vec![f(".text/f.pdf.txt", "eingebetteter Text"), f(".text/g.pdf.txt", "G")]);
        assert_eq!(n.prepared_text("f.pdf"), None, "the PDF is newer than its text");
        fs::write(d.join("g.pdf"), "%PDF").unwrap();
        assert_eq!(n.prepared_text("g.pdf"), None, "embedded text never stands in for a folder PDF");
    }
}
