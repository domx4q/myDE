//! Project-wide symbols (C and other built-in languages) from the own scanner (clangd only knows open and included files
//! without a `compile_commands.json`). Disk files are cached by modification time and size.

use myde_core::Lang;
use myde_core::symbols::{SymKind, Symbol, has_symbols, scan_lang};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_BYTES: u64 = 1024 * 1024;

/// Files the scanner reads: C and every built-in language with definition words.
pub fn has_scanner(p: &Path) -> bool {
    has_symbols(Lang::from_path(p))
}

#[derive(Default)]
pub struct SymbolIndex {
    cache: HashMap<PathBuf, (Option<SystemTime>, u64, Vec<Symbol>)>,
}

impl SymbolIndex {
    /// Symbols of the C files among `files`; `open` returns the text of open documents. A
    /// prototype is dropped when a definition with the same name exists anywhere.
    pub fn collect(&mut self, files: &[PathBuf], open: &dyn Fn(&Path) -> Option<String>) -> Vec<(PathBuf, Symbol)> {
        let mut out = Vec::new();
        for f in files.iter().filter(|f| has_scanner(f)) {
            let syms = match open(f) {
                Some(text) if text.len() as u64 <= MAX_BYTES => scan_lang(Lang::from_path(f), &text),
                Some(_) => continue,
                None => match self.scan_disk(f) {
                    Some(s) => s,
                    None => continue,
                },
            };
            out.extend(syms.into_iter().map(|s| (f.clone(), s)));
        }
        let defined: HashSet<String> =
            out.iter().filter(|(_, s)| s.kind == SymKind::Function).map(|(_, s)| s.name.clone()).collect();
        out.retain(|(_, s)| s.kind != SymKind::Prototype || !defined.contains(&s.name));
        out
    }

    /// Unreadable, non-UTF-8 and oversized files have no symbols.
    fn scan_disk(&mut self, f: &Path) -> Option<Vec<Symbol>> {
        let meta = std::fs::metadata(f).ok()?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return None;
        }
        let mtime = meta.modified().ok();
        if let Some((t, len, syms)) = self.cache.get(f)
            && *t == mtime
            && *len == meta.len()
        {
            return Some(syms.clone());
        }
        let text = String::from_utf8(std::fs::read(f).ok()?).ok()?;
        let syms = scan_lang(Lang::from_path(f), &text);
        self.cache.insert(f.to_path_buf(), (mtime, meta.len(), syms.clone()));
        Some(syms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-symindex-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(v: &[(PathBuf, Symbol)]) -> Vec<(String, SymKind)> {
        v.iter().map(|(_, s)| (s.name.clone(), s.kind)).collect()
    }

    #[test]
    fn prototypes_yield_to_definitions_and_open_text_wins() {
        let d = tmp("proto");
        fs::write(d.join("a.h"), "int add(int a, int b);\nint lonely(void);\n").unwrap();
        fs::write(d.join("a.c"), "int add(int a, int b) { return a + b; }\n").unwrap();
        fs::write(d.join("notes.txt"), "int not_c(void) { }\n").unwrap();
        fs::write(d.join("bad.c"), [0xff, 0xfe, b'x']).unwrap();
        fs::write(d.join("big.c"), "int big(void) { }\n".repeat(70_000)).unwrap();
        let files: Vec<PathBuf> =
            ["a.h", "a.c", "notes.txt", "bad.c", "big.c", "missing.c"].iter().map(|f| d.join(f)).collect();
        let mut idx = SymbolIndex::default();
        let none = |_: &Path| None;
        let got = names(&idx.collect(&files, &none));
        assert_eq!(got, vec![("lonely".to_string(), SymKind::Prototype), ("add".to_string(), SymKind::Function)]);
        let a_c = d.join("a.c");
        let open = |p: &Path| (p == a_c).then(|| "int fresh(void) { }\n".to_string());
        let got = names(&idx.collect(&files, &open));
        assert!(got.contains(&("fresh".to_string(), SymKind::Function)), "{got:?}");
        assert!(got.contains(&("add".to_string(), SymKind::Prototype)), "no definition left: {got:?}");
    }

    #[test]
    fn disk_files_are_cached_until_they_change() {
        let d = tmp("cache");
        let f = d.join("a.c");
        fs::write(&f, "int one(void) { }\n").unwrap();
        let mut idx = SymbolIndex::default();
        let none = |_: &Path| None;
        assert_eq!(names(&idx.collect(std::slice::from_ref(&f), &none))[0].0, "one");
        fs::write(&f, "int two_two(void) { }\n").unwrap();
        assert_eq!(names(&idx.collect(std::slice::from_ref(&f), &none))[0].0, "two_two", "size changed: rescanned");
    }
}
