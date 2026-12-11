//! Bracket pairs, ignoring brackets inside strings and comments.

use crate::document::Document;
use crate::lexer::{Lang, LexState, Tok, lex_line};
use crate::movement::put;
use crate::selection::Selections;
use crate::text::{line_start, line_string};
use ropey::Rope;

fn is_open(c: char) -> bool {
    matches!(c, '(' | '[' | '{')
}

fn is_bracket(c: char) -> bool {
    "()[]{}".contains(c)
}

// chisle: scans the whole document; fine for exam-sized files, cache per version in the app.
pub fn scan(rope: &Rope, lang: Lang) -> Vec<(usize, char)> {
    scan_lines(rope, lang, 0, rope.len_lines() - 1, LexState::Normal)
}

/// Brackets on lines `first..=last`; `state` is the lexer state at the start of `first`.
pub fn scan_lines(rope: &Rope, lang: Lang, first: usize, last: usize, state: LexState) -> Vec<(usize, char)> {
    let mut out = Vec::new();
    let mut state = state;
    for line in first..=last {
        let text = line_string(rope, line);
        let ls = line_start(rope, line);
        let chars: Vec<char> = text.chars().collect();
        if !lang.is_code() {
            out.extend(chars.iter().enumerate().filter(|(_, c)| is_bracket(**c)).map(|(i, c)| (ls + i, *c)));
            continue;
        }
        let (spans, next) = lex_line(lang, &text, state);
        state = next;
        for s in spans.iter().filter(|s| s.tok == Tok::Punct && is_bracket(chars[s.start])) {
            out.push((ls + s.start, chars[s.start]));
        }
    }
    out
}

fn partner(list: &[(usize, char)], i: usize) -> Option<usize> {
    let mut depth = 0i32;
    if is_open(list[i].1) {
        for (j, b) in list.iter().enumerate().skip(i) {
            depth += if is_open(b.1) { 1 } else { -1 };
            if depth == 0 {
                return Some(j);
            }
        }
    } else {
        for j in (0..=i).rev() {
            depth += if is_open(list[j].1) { -1 } else { 1 };
            if depth == 0 {
                return Some(j);
            }
        }
    }
    None
}

pub fn matching(list: &[(usize, char)], pos: usize) -> Option<(usize, usize)> {
    let find = |p: usize| list.binary_search_by_key(&p, |b| b.0).ok();
    let i = find(pos).or_else(|| pos.checked_sub(1).and_then(find))?;
    partner(list, i).map(|j| (list[i].0, list[j].0))
}

pub fn enclosing(list: &[(usize, char)], from: usize, to: usize, only: Option<char>) -> Option<(usize, usize)> {
    let end = list.partition_point(|b| b.0 < from);
    let mut depth = 0i32;
    // The n-th unclosed opener (going back) closes where the brackets from `end` on first have
    // n more closers than openers: one forward scan serves all of them (a `partner` scan per
    // opener was quadratic with many unclosed ones).
    let (mut unclosed, mut j, mut ahead) = (0i32, end, 0i32);
    for i in (0..end).rev() {
        if !is_open(list[i].1) {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            unclosed += 1;
            while ahead < unclosed && j < list.len() {
                ahead += if is_open(list[j].1) { -1 } else { 1 };
                j += 1;
            }
            if ahead < unclosed {
                return None; // no partner, nor for any opener further out
            }
            if list[j - 1].0 >= to && only.is_none_or(|c| c == list[i].1) {
                return Some((list[i].0, list[j - 1].0));
            }
        }
    }
    None
}

pub fn code_block_start(doc: &Document, list: &[(usize, char)], extend: bool) -> Selections {
    doc.sels().map(|s| enclosing(list, s.head, s.head, Some('{')).map_or(s, |(o, _)| put(s, o, extend)))
}

pub fn code_block_end(doc: &Document, list: &[(usize, char)], extend: bool) -> Selections {
    doc.sels().map(|s| enclosing(list, s.head, s.head, Some('{')).map_or(s, |(_, c)| put(s, c, extend)))
}

pub fn match_brace(doc: &Document, list: &[(usize, char)]) -> Selections {
    doc.sels().map(|s| matching(list, s.head).map_or(s, |(_, p)| put(s, p, false)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{doc, run_sels};

    fn list(s: &str) -> Vec<(usize, char)> {
        scan(&Rope::from_str(s), Lang::C)
    }

    #[test]
    fn scan_skips_strings_and_comments() {
        assert_eq!(list("f(\"(\", x) // )"), vec![(1, '('), (8, ')')]);
        assert_eq!(list("/* { */ {\n}"), vec![(8, '{'), (10, '}')]);
    }

    #[test]
    fn matching_pairs() {
        let l = list("f(a)");
        assert_eq!(matching(&l, 2), Some((1, 3)));
        assert_eq!(matching(&l, 4), Some((3, 1)));
        assert_eq!(matching(&l, 0), None);
    }

    #[test]
    fn enclosing_innermost() {
        let l = list("{ a(b c) }");
        assert_eq!(enclosing(&l, 5, 5, None), Some((3, 7)));
        assert_eq!(enclosing(&l, 5, 5, Some('{')), Some((0, 9)));
        assert_eq!(enclosing(&l, 3, 8, None), Some((0, 9)));
        assert_eq!(enclosing(&list("a(b"), 2, 2, None), None);
    }

    #[test]
    fn block_navigation() {
        let l = |s: &str| scan(&doc(s).rope().clone(), Lang::C);
        let src = "{ x(|1); }";
        assert_eq!(run_sels(src, |d| code_block_start(d, &l(src), false)), "|{ x(1); }");
        assert_eq!(run_sels(src, |d| code_block_end(d, &l(src), false)), "{ x(1); |}");
        let src = "f(a|)";
        assert_eq!(run_sels(src, |d| match_brace(d, &l(src))), "f|(a)");
    }
}
