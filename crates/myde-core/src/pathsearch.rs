//! Find in Path: hits of a regex in one text, and the edit that replaces chosen hits.

use crate::document::{Document, Edit};
use crate::search::expand;
use crate::transaction::{Assoc, Change, Transaction};
use regex::Regex;
use std::path::{Path, PathBuf};

pub const MAX_HITS: usize = 2000;
pub const MAX_BYTES: u64 = 1 << 20;
const LINE_CAP: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// 0-based line and character column of the match start.
    pub line: usize,
    pub col: usize,
    /// Match length in characters (cut at the line end).
    pub len: usize,
    /// The line without its line break (at most 300 characters).
    pub text: String,
    /// The matched text, to detect changes before replacing.
    pub matched: String,
}

pub fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(8192)].contains(&0)
}

pub fn search_text(path: &Path, text: &str, re: &Regex, limit: usize) -> Vec<Hit> {
    let mut out = Vec::new();
    let (mut line, mut line_start, mut scanned) = (0usize, 0usize, 0usize);
    for m in re.find_iter(text).filter(|m| !m.is_empty()) {
        if out.len() >= limit {
            break;
        }
        line += text[scanned..m.start()].matches('\n').count();
        scanned = m.start();
        line_start = text[..m.start()].rfind('\n').map_or(0, |i| i + 1).max(line_start);
        let line_end = text[m.start()..].find('\n').map_or(text.len(), |i| m.start() + i);
        let full = text[line_start..line_end].trim_end_matches('\r');
        let col = text[line_start..m.start()].chars().count();
        let len = text[m.start()..m.end().min(line_end)].chars().count();
        out.push(Hit {
            path: path.to_path_buf(),
            line,
            col,
            len,
            text: full.chars().take(LINE_CAP).collect(),
            matched: m.as_str().to_string(),
        });
    }
    out
}

/// One edit replacing every hit whose text is still there; returns it and the number skipped.
pub fn replacement_edit(doc: &Document, hits: &[Hit], re: &Regex, repl: &str, regex: bool) -> (Option<Edit>, usize) {
    let rope = doc.rope();
    let mut changes = Vec::new();
    let mut skipped = 0;
    for h in hits {
        let ok = h.line < rope.len_lines() && {
            let start = rope.line_to_char(h.line) + h.col;
            let n = h.matched.chars().count();
            start + n <= rope.len_chars() && rope.slice(start..start + n) == *h.matched.as_str()
        };
        if !ok {
            skipped += 1;
            continue;
        }
        let from = rope.line_to_char(h.line) + h.col;
        let to = from + h.matched.chars().count();
        changes.push(Change { from, to, text: expand(re, &h.matched, repl, regex) });
    }
    changes.sort_by_key(|c| c.from);
    changes.dedup_by(|b, a| b.from < a.to);
    if changes.is_empty() {
        return (None, skipped);
    }
    let tx = Transaction::new(rope, changes);
    let sels = doc.sels().map(|s| crate::Selection::caret(tx.map_pos(s.head, Assoc::After)));
    (Some(Edit::new(tx, sels)), skipped)
}

/// The hit's line after replacing this hit.
pub fn replaced_line(h: &Hit, re: &Regex, repl: &str, regex: bool) -> String {
    let before: String = h.text.chars().take(h.col).collect();
    let after: String = h.text.chars().skip(h.col + h.len).collect();
    format!("{before}{}{after}", expand(re, &h.matched, repl, regex))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Query;

    fn re(t: &str) -> Regex {
        Query { text: t.into(), ..Default::default() }.compile().unwrap().unwrap()
    }

    #[test]
    fn hits_have_lines_columns_and_text() {
        let hits = search_text(Path::new("/p/a.c"), "int ä = x;\r\n  x(x);\n", &re("x"), 10);
        let v: Vec<(usize, usize, usize, &str)> =
            hits.iter().map(|h| (h.line, h.col, h.len, h.text.as_str())).collect();
        assert_eq!(v, vec![(0, 8, 1, "int ä = x;"), (1, 2, 1, "  x(x);"), (1, 4, 1, "  x(x);")]);
        assert_eq!(search_text(Path::new("a"), "xxxx", &re("x"), 2).len(), 2);
    }

    #[test]
    fn binary_detection() {
        assert!(is_binary(b"ab\0cd"));
        assert!(!is_binary("ä text".as_bytes()));
    }

    #[test]
    fn replacement_edit_skips_changed_places() {
        let doc = Document::new(PathBuf::from("/p/a.c"), "foo foo\nfoo\n");
        let r = re("foo");
        let mut hits = search_text(Path::new("/p/a.c"), "foo foo\nfoo\n", &r, 10);
        hits[2].matched = "bar".into(); // the text there changed since the search
        let (e, skipped) = replacement_edit(&doc, &hits, &r, "qux", false);
        let mut doc = doc;
        doc.apply(e.unwrap()).unwrap();
        assert_eq!((doc.rope().to_string().as_str(), skipped), ("qux qux\nfoo\n", 1));
        let rr = Query { text: "(o+)".into(), regex: true, ..Default::default() }.compile().unwrap().unwrap();
        let doc = Document::new(PathBuf::from("/p/a.c"), "foo\n");
        let hits = search_text(Path::new("/p/a.c"), "foo\n", &rr, 10);
        let (e, _) = replacement_edit(&doc, &hits, &rr, "<$1>", true);
        let mut doc = doc;
        doc.apply(e.unwrap()).unwrap();
        assert_eq!(doc.rope().to_string(), "f<oo>\n");
    }

    #[test]
    fn replaced_line_preview() {
        let r = re("count");
        let h = &search_text(Path::new("a"), "int count = 1;\n", &r, 1)[0];
        assert_eq!(replaced_line(h, &r, "total", false), "int total = 1;");
    }
}
