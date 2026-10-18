//! Text positions as language servers count them (line, character; UTF-32 = char offsets) and
//! completion items. Shared by the editor and the language-server client, so the editor works
//! without the `lsp` feature.

use crate::text::{last_line, line_end, line_start};
use crate::{Change, Rope};
use std::path::PathBuf;

pub type LspPos = (u32, u32);
pub type LspRange = (LspPos, LspPos);

pub fn to_lsp(rope: &Rope, pos: usize) -> LspPos {
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    (line as u32, (pos - line_start(rope, line)) as u32)
}

pub fn from_lsp(rope: &Rope, (line, ch): LspPos) -> usize {
    if line as usize > last_line(rope) {
        // Past the last line, like VS Code: the document end (a range "up to the next line").
        return rope.len_chars();
    }
    let line = line as usize;
    (line_start(rope, line) + ch as usize).min(line_end(rope, line))
}

/// How a language server counts characters in a line (`positionEncoding`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Enc {
    Utf8,
    /// The LSP default: what a server uses when it says nothing.
    Utf16,
    /// Chars, as myDE counts them.
    #[default]
    Utf32,
}

impl Enc {
    /// From the server's `capabilities.positionEncoding` (absent: UTF-16).
    pub fn from_name(name: Option<&str>) -> Enc {
        match name {
            Some("utf-8") => Enc::Utf8,
            Some("utf-32") => Enc::Utf32,
            _ => Enc::Utf16,
        }
    }

    fn width(self, c: char) -> usize {
        match self {
            Enc::Utf8 => c.len_utf8(),
            Enc::Utf16 => c.len_utf16(),
            Enc::Utf32 => 1,
        }
    }
}

/// Like `to_lsp`, counted in `enc`.
pub fn to_lsp_in(rope: &Rope, pos: usize, enc: Enc) -> LspPos {
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    let start = line_start(rope, line);
    let units: usize = rope.slice(start..pos).chars().map(|c| enc.width(c)).sum();
    (line as u32, units as u32)
}

/// Like `from_lsp`, counted in `enc`; an offset inside a character means that character.
pub fn from_lsp_in(rope: &Rope, (line, units): LspPos, enc: Enc) -> usize {
    if line as usize > last_line(rope) {
        // Past the last line, like VS Code: the document end (a range "up to the next line").
        return rope.len_chars();
    }
    let line = line as usize;
    let (start, end) = (line_start(rope, line), line_end(rope, line));
    let mut seen = 0usize;
    for (k, c) in rope.slice(start..end).chars().enumerate() {
        let w = enc.width(c);
        if seen + w > units as usize {
            return start + k;
        }
        seen += w;
    }
    end
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: String,
    pub kind: u32,
    pub filter: String,
    pub sort: String,
    pub text: String,
    pub snippet: bool,
    pub range: Option<LspRange>,
}

/// Plain text of an LSP snippet plus the caret offset (first tab stop, else the end).
/// Calls collapse to `name()` with the caret inside, like CLion: arguments are typed, not templated.
pub fn strip_snippet(s: &str) -> (String, usize) {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut n = 0usize;
    let mut caret: Option<usize> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            out.push(chars[i + 1]);
            n += 1;
            i += 2;
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'{') {
            let mut depth = 0;
            let mut j = i + 1;
            while j < chars.len() {
                if chars[j] == '{' {
                    depth += 1;
                } else if chars[j] == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            caret.get_or_insert(n);
            i = j + 1;
            continue;
        }
        if c == '$' && chars.get(i + 1).is_some_and(char::is_ascii_digit) {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            caret.get_or_insert(n);
            i = j;
            continue;
        }
        out.push(c);
        n += 1;
        i += 1;
    }
    if let (Some(open), Some(close)) = (out.find('('), out.rfind(')'))
        && open < close
        && out[open + 1..close].chars().all(|c| c == ',' || c.is_whitespace())
    {
        let open_chars = out[..open].chars().count();
        let had_args =
            caret.is_some_and(|c| c > open_chars && c <= open_chars + 1 + out[open + 1..close].chars().count());
        out = format!("{}(){}", &out[..open], &out[close + 1..]);
        let caret = if had_args { open_chars + 1 } else { out.chars().count() };
        return (out, caret);
    }
    let len = out.chars().count();
    (out, caret.unwrap_or(len))
}

/// LSP text edits (all relative to the same document state) → sorted changes. A replacement sent
/// twice counts once; edits that overlap otherwise, run backwards or start lines past the end
/// give `None` (they were made for another text, and half of them would break the code).
pub fn edits_to_changes(rope: &Rope, edits: &[(LspRange, String)]) -> Option<Vec<Change>> {
    edits_to_changes_in(rope, edits, Enc::Utf32)
}

/// Like `edits_to_changes`, positions counted in `enc`.
pub fn edits_to_changes_in(rope: &Rope, edits: &[(LspRange, String)], enc: Enc) -> Option<Vec<Change>> {
    // One line past the end is the end for servers that count a last line break as a line.
    let last = last_line(rope);
    if edits.iter().any(|(r, _)| r.0 > r.1 || r.0.0 as usize > last + 1) {
        return None;
    }
    // Past the last line is the end (a whole-text replacement ends at line `line count`), not
    // the start of the last line.
    let at = |p: LspPos| if p.0 as usize > last { rope.len_chars() } else { from_lsp_in(rope, p, enc) };
    let mut v: Vec<Change> = edits
        .iter()
        .map(|(r, t)| {
            let from = at(r.0);
            Change { from, to: at(r.1).max(from), text: t.clone() }
        })
        .collect();
    v.sort_by_key(|c| (c.from, c.to));
    let mut out: Vec<Change> = Vec::with_capacity(v.len());
    for c in v {
        match out.last() {
            Some(l) if l.from < l.to && *l == c => continue,
            Some(l) if c.from < l.to => return None,
            _ => out.push(c),
        }
    }
    Some(out)
}

/// Edits of one file inside a `WorkspaceEdit`.
pub type FileEdits = (PathBuf, Vec<(LspRange, String)>);

/// Parameter info: the signature and the active parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub label: String,
    /// Char range of the active parameter inside `label`.
    pub active: Option<(usize, usize)>,
}

#[cfg(test)]
mod enc_tests {
    use super::*;

    #[test]
    fn positions_in_every_encoding() {
        // a ä 😀 b: 1 + 1 + 1 chars; UTF-16 counts the emoji twice, UTF-8 ä twice and 😀 four times.
        let rope = Rope::from_str("x\naä😀b");
        let b = 2 + 3; // char index of b
        assert_eq!(to_lsp_in(&rope, b, Enc::Utf32), (1, 3));
        assert_eq!(to_lsp_in(&rope, b, Enc::Utf16), (1, 4));
        assert_eq!(to_lsp_in(&rope, b, Enc::Utf8), (1, 7));
        for enc in [Enc::Utf8, Enc::Utf16, Enc::Utf32] {
            assert_eq!(from_lsp_in(&rope, to_lsp_in(&rope, b, enc), enc), b, "{enc:?}");
        }
        // Past the end of the line, and inside the emoji (UTF-16 offset 3): clamped, never panics.
        assert_eq!(from_lsp_in(&rope, (1, 99), Enc::Utf16), rope.len_chars());
        assert_eq!(from_lsp_in(&rope, (1, 3), Enc::Utf16), 4);
        assert_eq!(from_lsp_in(&rope, (9, 0), Enc::Utf16), rope.len_chars(), "line past the end: document end");
    }

    #[test]
    fn range_ending_after_the_last_line_reaches_the_document_end() {
        // A whole-file edit of "a\nb" (no final newline) ends at (2, 0), the line after the last one.
        let rope = Rope::from_str("a\nb");
        for enc in [Enc::Utf8, Enc::Utf16, Enc::Utf32] {
            let ch = edits_to_changes_in(&rope, &[(((0, 0), (2, 0)), "X\n".into())], enc);
            assert_eq!((ch[0].from, ch[0].to), (0, 3), "{enc:?}: must not leave the last line behind");
        }
        assert_eq!(from_lsp(&rope, (2, 0)), 3);
    }

    #[test]
    fn encoding_names_from_the_server() {
        assert_eq!(Enc::from_name(Some("utf-8")), Enc::Utf8);
        assert_eq!(Enc::from_name(Some("utf-32")), Enc::Utf32);
        assert_eq!(Enc::from_name(None), Enc::Utf16, "LSP default");
    }

    #[test]
    fn edits_in_utf16() {
        let rope = Rope::from_str("😀ab");
        let ch = edits_to_changes_in(&rope, &[(((0, 2), (0, 3)), "X".into())], Enc::Utf16).unwrap();
        assert_eq!((ch[0].from, ch[0].to), (1, 2));
    }

    #[test]
    fn backward_ranges_and_lines_far_past_the_end_are_refused() {
        let rope = Rope::from_str("ab\ncd");
        let one = |r: LspRange| edits_to_changes(&rope, &[(r, "X".into())]);
        assert_eq!(one(((0, 2), (0, 1))), None, "backwards");
        assert_eq!(one(((1, 0), (0, 1))), None, "backwards over lines");
        assert_eq!(one(((7, 0), (7, 0))), None, "made for a longer text");
        let end = one(((2, 0), (2, 0))).unwrap();
        assert_eq!((end[0].from, end[0].to), (5, 5), "the line after the last one is the end");
        assert_eq!(one(((1, 0), (9, 0))).unwrap()[0].to, 5, "an end past the text is the end");
        // A whole-text replacement up to (line count, 0) keeps no last line without line break.
        let all = edits_to_changes(&rope, &[(((0, 0), (2, 0)), "x\n".into())]).unwrap();
        assert_eq!((all[0].from, all[0].to), (0, 5));
    }
}
