//! Find in Path: hits of a regex in one text, and the edit that replaces chosen hits.

use crate::document::{Document, Edit};
use crate::search::expand;
use crate::transaction::{Assoc, Change, Transaction};
use regex::Regex;
use std::path::{Path, PathBuf};

pub const MAX_HITS: usize = 2000;
pub const MAX_BYTES: u64 = 1 << 20;
const LINE_CAP: usize = 300;
/// A hit further right than this is listed from `LEAD` characters before it, else a long line (a
/// paragraph of a note) would not show it.
const FAR: usize = 60;
const LEAD: usize = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// 0-based line and character column of the match start.
    pub line: usize,
    pub col: usize,
    /// Match length in characters (cut at the line end).
    pub len: usize,
    /// The line from character `from` on, without its line break (at most 300 characters).
    pub text: String,
    pub from: usize,
    /// The matched text, to detect changes before replacing.
    pub matched: String,
}

pub fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(8192)].contains(&0)
}

pub fn search_text(path: &Path, text: &str, re: &Regex, limit: usize) -> Vec<Hit> {
    let mut out = Vec::new();
    // Line, its bounds and the column carry over between hits: rescanning a long line (minified
    // code) for each of its hits would be quadratic.
    let (mut line, mut line_start, mut line_end, mut scanned, mut col) = (0usize, 0usize, None, 0usize, 0usize);
    for m in re.find_iter(text).filter(|m| !m.is_empty()) {
        if out.len() >= limit {
            break;
        }
        let gap = &text[scanned..m.start()];
        match gap.rfind('\n') {
            Some(i) => {
                line += gap.matches('\n').count();
                line_start = scanned + i + 1;
                line_end = None;
                col = text[line_start..m.start()].chars().count();
            }
            None => col += gap.chars().count(),
        }
        scanned = m.start();
        let line_end =
            *line_end.get_or_insert_with(|| text[m.start()..].find('\n').map_or(text.len(), |i| m.start() + i));
        let from = if col > FAR { col - LEAD } else { 0 };
        let shown = match text[line_start..m.start()].char_indices().rev().nth(LEAD - 1) {
            Some((b, _)) if from > 0 => line_start + b,
            _ => line_start,
        };
        let full = text[shown..line_end].trim_end_matches('\r');
        let len = text[m.start()..m.end().min(line_end)].chars().count();
        out.push(Hit {
            path: path.to_path_buf(),
            line,
            col,
            len,
            text: full.chars().take(LINE_CAP).collect(),
            from,
            matched: m.as_str().to_string(),
        });
    }
    out
}

/// The replacement text of hit `h`, which starts at byte `start` of `full` (the whole text, as
/// searched: `\B`, `^`, look-around and matches over several lines see their context). `None`
/// when it no longer matches there.
fn replacement(full: &str, start: usize, h: &Hit, re: &Regex, repl: &str, regex: bool) -> Option<String> {
    if !regex {
        return Some(repl.to_string());
    }
    let caps = re.captures_at(full, start)?;
    let m = caps.get(0)?;
    if m.start() != start || m.as_str() != h.matched {
        return None;
    }
    let mut out = String::new();
    caps.expand(&crate::search::template(re, repl), &mut out);
    Some(out)
}

/// One edit replacing every hit whose text is still there; returns it and the number skipped.
pub fn replacement_edit(doc: &Document, hits: &[Hit], re: &Regex, repl: &str, regex: bool) -> (Option<Edit>, usize) {
    let rope = doc.rope();
    let full = if regex { rope.to_string() } else { String::new() };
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
        let start = if regex { rope.char_to_byte(from) } else { 0 };
        let Some(text) = replacement(&full, start, h, re, repl, regex) else {
            skipped += 1;
            continue;
        };
        changes.push(Change { from, to, text });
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

/// The hit's line (from character `from` on) after replacing this hit; new line breaks as `↵`.
pub fn replaced_line(h: &Hit, re: &Regex, repl: &str, regex: bool) -> String {
    let col = h.col - h.from;
    let before: String = h.text.chars().take(col).collect();
    let after: String = h.text.chars().skip(col + h.len).collect();
    // In its line, where `\B` or `$` at the edges hold; a match over several lines on its own.
    let new =
        replacement(&h.text, before.len(), h, re, repl, regex).unwrap_or_else(|| expand(re, &h.matched, repl, regex));
    format!("{before}{}{after}", new.replace('\n', "↵"))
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
        let doc = Document::new(PathBuf::from("/p/a.c"), "foo\n");
        let (e, _) = replacement_edit(&doc, &hits, &rr, "$1x", true);
        let mut doc = doc;
        doc.apply(e.unwrap()).unwrap();
        assert_eq!(doc.rope().to_string(), "foox\n", "`$1x` is group 1 and `x`");
        assert_eq!(replaced_line(&hits[0], &rr, "$1x", true), "foox");
    }

    #[test]
    fn replaced_line_preview() {
        let r = re("count");
        let h = &search_text(Path::new("a"), "int count = 1;\n", &r, 1)[0];
        assert_eq!(replaced_line(h, &r, "total", false), "int total = 1;");
    }

    #[test]
    fn regex_replacement_uses_the_context_of_the_match() {
        let r = Query { text: r"\Bfoo".into(), regex: true, ..Default::default() }.compile().unwrap().unwrap();
        let doc = Document::new(PathBuf::from("/p/a.c"), "xfoo\n");
        let hits = search_text(Path::new("/p/a.c"), "xfoo\n", &r, 10);
        let (e, skipped) = replacement_edit(&doc, &hits, &r, "bar", true);
        let mut doc = doc;
        doc.apply(e.unwrap()).unwrap();
        assert_eq!((doc.rope().to_string().as_str(), skipped), ("xbar\n", 0));
    }

    #[test]
    fn regex_hits_over_several_lines_are_replaced() {
        let r = Query { text: r"(\w+)\n(\w+)".into(), regex: true, ..Default::default() }.compile().unwrap().unwrap();
        let text = "foo\nbar\n";
        let hits = search_text(Path::new("/p/a.c"), text, &r, 10);
        let mut doc = Document::new(PathBuf::from("/p/a.c"), text);
        let (e, skipped) = replacement_edit(&doc, &hits, &r, "$2 $1", true);
        assert_eq!(skipped, 0);
        doc.apply(e.unwrap()).unwrap();
        assert_eq!(doc.rope().to_string(), "bar foo\n");
    }

    #[test]
    fn a_hit_far_right_is_listed_with_its_surroundings() {
        let r = re("nadel");
        let line = format!("{}nadel{}", "äb ".repeat(200), " x".repeat(400));
        let text = format!("kurz nadel\n{line}\n");
        let hits = search_text(Path::new("n.md"), &text, &r, 10);
        assert_eq!((hits[0].from, hits[0].text.as_str()), (0, "kurz nadel"));
        let h = &hits[1];
        assert_eq!((h.line, h.col, h.from), (1, 600, 570));
        assert_eq!(h.text.chars().skip(h.col - h.from).take(h.len).collect::<String>(), "nadel");
        assert_eq!(h.text.chars().count(), 300);
        let new = replaced_line(h, &r, "heu", false);
        assert!(new.starts_with(&"äb ".repeat(10)) && new.contains(" heu x"), "{new}");
    }

    #[test]
    fn the_preview_uses_the_context_and_shows_line_breaks() {
        let r = Query { text: r"\Bfoo".into(), regex: true, ..Default::default() }.compile().unwrap().unwrap();
        let h = &search_text(Path::new("a"), "xfoo y\n", &r, 1)[0];
        assert_eq!(replaced_line(h, &r, r"bar\n", true), "xbar↵ y");
    }
}
