//! What clangd does not know by itself when it is asked about a whole project: closed files (without
//! a compile_commands.json it has read only what was open once) and the bodies of macros.

use crate::app::App;
use crate::lsp::Stamp;
use crate::refactor::disk_text;
use myde_core::decl::word_hits;
use myde_core::text::is_word_char;
use myde_core::{Lang, project};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 5000;
const MAX_BYTES: u64 = 1 << 20;
/// More closed files with the name than this: a project of that size has a compile_commands.json,
/// with which clangd reads everything itself.
const MAX_READ: usize = 200;

fn is_c(path: &Path) -> bool {
    matches!(Lang::from_path(path).id, "c" | "cpp")
}

/// One `#define`: its name, the names in its body and where they stand (line, column).
struct Macro {
    name: String,
    body: Vec<(String, usize, usize)>,
}

/// The macros defined in `text`; their parameters are no names of the body.
fn macros(text: &str, lang: Lang) -> Vec<Macro> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut n = 0;
    while n < lines.len() {
        let first = n;
        n += 1;
        let Some(rest) = lines[first].trim_start().strip_prefix('#').map(str::trim_start) else { continue };
        let Some(rest) = rest.strip_prefix("define").filter(|r| r.starts_with([' ', '\t'])) else { continue };
        while lines[n - 1].trim_end().ends_with('\\') && n < lines.len() {
            n += 1;
        }
        let rest = rest.trim_start();
        let name: String = rest.chars().take_while(|&c| is_word_char(c)).collect();
        let after = &rest[name.len()..];
        let params = after.strip_prefix('(').and_then(|p| p.split(')').next()).unwrap_or("");
        let params: HashSet<&str> = params.split(',').map(str::trim).collect();
        let body_col = lines[first].chars().count() - after.chars().count();
        let text = lines[first..n].join("\n");
        let words: HashSet<&str> = text.split(|c| !is_word_char(c)).filter(|w| !w.is_empty()).collect();
        let body = words
            .into_iter()
            .filter(|w| !params.contains(w))
            .flat_map(|w| word_hits(&text, lang, w).into_iter().map(move |(l, c)| (w.to_string(), l, c)))
            .filter(|&(_, l, c)| l > 0 || c >= body_col)
            .map(|(w, l, c)| (w, first + l, c))
            .collect();
        out.push(Macro { name, body });
    }
    out
}

impl App {
    /// The project's C and C++ files: open ones as their tab shows them, others from disk.
    fn c_files(&self) -> Vec<(PathBuf, String)> {
        let listed = project::list_files(&self.root, MAX_FILES).files.into_iter().map(|r| self.root.join(r));
        // A tab in the hex view shows a dump (and the server never got it): its file counts as closed.
        let mut out: Vec<(PathBuf, String)> = listed
            .filter(|p| is_c(p) && !self.docs.iter().any(|d| d.doc.path == *p && d.hex.is_none()))
            .filter_map(|p| disk_text(&p, MAX_BYTES).map(|t| (p, t)))
            .collect();
        let open = self.docs.iter().filter(|d| is_c(&d.doc.path) && d.hex.is_none());
        out.extend(open.map(|d| (d.doc.path.clone(), d.doc.rope().to_string())));
        out
    }

    /// Closed files clangd has to read before a question about `word`, asked in `from`: those that
    /// use the word and were never shown to it, and those it knows in an older state.
    pub(crate) fn unread_files(&self, from: &Path, word: &str) -> Vec<(PathBuf, String, Stamp)> {
        let Some(read) = self.lsp.read_by(from).filter(|_| is_c(from) && from.starts_with(&self.root)) else {
            return Vec::new();
        };
        let closed = |p: &Path| !self.docs.iter().any(|d| d.doc.path == p && d.hex.is_none());
        let stamp = |p: &Path| std::fs::metadata(p).map_or((None, 0), |m| (m.modified().ok(), m.len()));
        let mut out = Vec::new();
        let files = self.c_files();
        // A file may use the word only through a macro.
        let mut names = vec![word.to_string()];
        let defined: Vec<Macro> = files.iter().flat_map(|(p, t)| macros(t, Lang::from_path(p))).collect();
        let mut i = 0;
        while i < names.len() {
            let users = defined.iter().filter(|m| m.body.iter().any(|b| b.0 == names[i]));
            let new: HashSet<&String> = users.map(|m| &m.name).filter(|n| !names.contains(n)).collect();
            let new: Vec<String> = new.into_iter().cloned().collect();
            names.extend(new);
            i += 1;
        }
        for (path, text) in files {
            let lang = Lang::from_path(&path);
            if closed(&path)
                && !read.contains_key(&path)
                && names.iter().any(|n| text.contains(n.as_str()) && !word_hits(&text, lang, n).is_empty())
            {
                let s = stamp(&path);
                out.push((path, text, s));
            }
        }
        if out.len() > MAX_READ {
            out.clear();
        }
        for (path, seen) in read {
            let now = stamp(&path);
            if closed(&path) && now != seen {
                // Deleted: an empty text takes its names out of clangd's index.
                let text = disk_text(&path, MAX_BYTES).unwrap_or_default();
                out.push((path, text, now));
            }
        }
        out
    }

    /// `word` is a macro of this project.
    pub(crate) fn is_project_macro(&self, word: &str) -> bool {
        self.c_files().iter().any(|(p, t)| macros(t, Lang::from_path(p)).iter().any(|m| m.name == word))
    }

    /// Where `word` stands in the bodies of the macros `used` and of those they use in turn
    /// (file, line, column). clangd reports such a use at the macro's name.
    pub(crate) fn macro_body_places(&self, used: Vec<String>, word: &str) -> Vec<(PathBuf, usize, usize)> {
        let mut defined: HashMap<String, Vec<(PathBuf, Macro)>> = HashMap::new();
        for (path, text) in self.c_files() {
            for m in macros(&text, Lang::from_path(&path)) {
                defined.entry(m.name.clone()).or_default().push((path.clone(), m));
            }
        }
        let (mut todo, mut seen, mut out) = (used, HashSet::new(), Vec::new());
        while let Some(name) = todo.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            for (path, m) in defined.get(&name).into_iter().flatten() {
                for (w, l, c) in &m.body {
                    if w == word {
                        out.push((path.clone(), *l, *c));
                    } else if defined.contains_key(w) {
                        todo.push(w.clone());
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_bodies_without_parameters_and_strings() {
        let t =
            "#define A(x, y) (x + sum(y) + \\\n    sum(x)) // sum\n# define B \"sum\" sum\n#define sum2 1\nint sum;\n";
        let m = macros(t, Lang::from_path(Path::new("a.c")));
        let hits = |i: usize, w: &str| {
            let mut v: Vec<_> = m[i].body.iter().filter(|b| b.0 == w).map(|b| (b.1, b.2)).collect();
            v.sort();
            v
        };
        assert_eq!(m.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["A", "B", "sum2"]);
        assert_eq!(hits(0, "sum"), [(0, 21), (1, 4)]);
        assert_eq!(hits(0, "x"), []);
        assert_eq!(hits(1, "sum"), [(2, 17)]);
    }

    /// A file in the hex view counts with its text on disk, not with the dump its tab shows.
    #[test]
    fn a_file_in_the_hex_view_is_read_from_disk() {
        let d = std::env::temp_dir().join(format!("myde-closed-hex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        std::fs::write(d.join("Makefile"), "all:\n").unwrap();
        std::fs::write(d.join("a.c"), "#define TWICE(x) ((x) * 2)\nint main(void) { return TWICE(1); }\n").unwrap();
        let mut a = crate::app::App::new(crate::app::Options {
            files: vec![d.join("a.c")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        assert!(a.is_project_macro("TWICE"));
        a.toggle_hex();
        assert!(a.docs[0].hex.is_some());
        assert!(a.is_project_macro("TWICE"), "from the file, not the dump");
        assert!(a.c_files().iter().all(|(_, t)| !t.starts_with("00000000")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
