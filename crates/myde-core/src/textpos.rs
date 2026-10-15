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
    let line = (line as usize).min(last_line(rope));
    (line_start(rope, line) + ch as usize).min(line_end(rope, line))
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

/// LSP text edits (all relative to the same document state) → sorted, non-overlapping changes.
pub fn edits_to_changes(rope: &Rope, edits: &[(LspRange, String)]) -> Vec<Change> {
    let mut v: Vec<Change> = edits
        .iter()
        .map(|(r, t)| {
            let from = from_lsp(rope, r.0);
            Change { from, to: from_lsp(rope, r.1).max(from), text: t.clone() }
        })
        .collect();
    v.sort_by_key(|c| (c.from, c.to));
    let mut out: Vec<Change> = Vec::with_capacity(v.len());
    for c in v {
        if out.last().is_some_and(|l| c.from < l.to) {
            continue;
        }
        out.push(c);
    }
    out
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
