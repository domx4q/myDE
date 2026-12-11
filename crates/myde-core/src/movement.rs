//! Caret movement commands (JetBrains semantics).

use crate::Settings;
use crate::document::Document;
use crate::selection::{Selection, Selections};
use crate::text::{
    first_non_ws, is_word_char, last_line, line_end as text_line_end, line_start as text_line_start, next_char,
    pos_at_col, prev_char, visual_col,
};
use ropey::Rope;

pub(crate) fn put(sel: Selection, head: usize, extend: bool) -> Selection {
    if extend { Selection { anchor: sel.anchor, head, goal: None } } else { Selection::caret(head) }
}

pub fn left(doc: &Document, extend: bool) -> Selections {
    let rope = doc.rope();
    doc.sels().map(|s| {
        if !extend && !s.is_empty() { Selection::caret(s.from()) } else { put(s, prev_char(rope, s.head), extend) }
    })
}

pub fn right(doc: &Document, extend: bool) -> Selections {
    let rope = doc.rope();
    doc.sels().map(|s| {
        if !extend && !s.is_empty() { Selection::caret(s.to()) } else { put(s, next_char(rope, s.head), extend) }
    })
}

pub fn vertical(doc: &Document, st: &Settings, extend: bool, delta: isize) -> Selections {
    let rope = doc.rope();
    let last = last_line(rope) as isize;
    doc.sels().map(|s| {
        let line = rope.char_to_line(s.head) as isize;
        let goal = s.goal.unwrap_or_else(|| visual_col(rope, s.head, st.tab_width));
        let target = (line + delta).clamp(0, last) as usize;
        let mut n = put(s, pos_at_col(rope, target, goal, st.tab_width), extend);
        n.goal = Some(goal);
        n
    })
}

/// Moves every caret to `line`, keeping its visual column.
pub fn to_line(doc: &Document, st: &Settings, line: usize, extend: bool) -> Selections {
    let rope = doc.rope();
    let line = line.min(last_line(rope));
    doc.sels().map(|s| {
        let goal = s.goal.unwrap_or_else(|| visual_col(rope, s.head, st.tab_width));
        let mut n = put(s, pos_at_col(rope, line, goal, st.tab_width), extend);
        n.goal = Some(goal);
        n
    })
}

/// Blank within a line: also no-break spaces (AltGr+Space) and other wide or narrow ones.
fn is_blank(c: char) -> bool {
    c.is_whitespace() && c != '\n'
}

pub fn next_word_end(rope: &Rope, pos: usize) -> usize {
    let len = rope.len_chars();
    let mut p = pos;
    if p < len && rope.char(p) == '\n' {
        return p + 1;
    }
    while p < len && is_blank(rope.char(p)) {
        p += 1;
    }
    if p < len && rope.char(p) == '\n' {
        return p;
    }
    if p < len && is_word_char(rope.char(p)) {
        while p < len && is_word_char(rope.char(p)) {
            p += 1;
        }
    } else {
        while p < len && !is_word_char(rope.char(p)) && !rope.char(p).is_whitespace() {
            p += 1;
        }
    }
    p
}

pub fn prev_word_start(rope: &Rope, pos: usize) -> usize {
    let mut p = pos;
    if p > 0 && rope.char(p - 1) == '\n' {
        return p - 1;
    }
    while p > 0 && is_blank(rope.char(p - 1)) {
        p -= 1;
    }
    if p > 0 && rope.char(p - 1) == '\n' {
        return p;
    }
    if p > 0 && is_word_char(rope.char(p - 1)) {
        while p > 0 && is_word_char(rope.char(p - 1)) {
            p -= 1;
        }
    } else {
        while p > 0 && !is_word_char(rope.char(p - 1)) && !rope.char(p - 1).is_whitespace() {
            p -= 1;
        }
    }
    p
}

pub fn word_right(doc: &Document, extend: bool) -> Selections {
    doc.sels().map(|s| put(s, next_word_end(doc.rope(), s.head), extend))
}

pub fn word_left(doc: &Document, extend: bool) -> Selections {
    doc.sels().map(|s| put(s, prev_word_start(doc.rope(), s.head), extend))
}

pub fn line_start(doc: &Document, extend: bool) -> Selections {
    let rope = doc.rope();
    doc.sels().map(|s| {
        let line = rope.char_to_line(s.head);
        let fnw = first_non_ws(rope, line);
        let target = if s.head == fnw { text_line_start(rope, line) } else { fnw };
        put(s, target, extend)
    })
}

/// Home without Smart Home: always the start of the line.
pub fn plain_line_start(doc: &Document, extend: bool) -> Selections {
    let rope = doc.rope();
    doc.sels().map(|s| put(s, text_line_start(rope, rope.char_to_line(s.head)), extend))
}

pub fn line_end(doc: &Document, extend: bool) -> Selections {
    let rope = doc.rope();
    doc.sels().map(|s| put(s, text_line_end(rope, rope.char_to_line(s.head)), extend))
}

pub fn doc_start(doc: &Document, extend: bool) -> Selections {
    Selections::single(put(doc.sels().primary(), 0, extend))
}

pub fn doc_end(doc: &Document, extend: bool) -> Selections {
    Selections::single(put(doc.sels().primary(), doc.rope().len_chars(), extend))
}

pub fn select_all(doc: &Document) -> Selections {
    Selections::single(Selection::new(0, doc.rope().len_chars()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{doc, run_sels, show, st};

    #[test]
    fn left_right_collapse_and_extend() {
        assert_eq!(run_sels("a«bc»d", |d| left(d, false)), "a|bcd");
        assert_eq!(run_sels("a«bc»d", |d| right(d, false)), "abc|d");
        assert_eq!(run_sels("a|bc", |d| right(d, true)), "a«b»c");
        assert_eq!(run_sels("|a", |d| left(d, false)), "|a");
        // A caret merging into a selection keeps its direction: the head stays where it moved.
        assert_eq!(run_sels("|a|b", |d| left(d, true)), "»a«b");
        assert_eq!(run_sels("a|b|", |d| right(d, true)), "a«b»");
    }

    #[test]
    fn vertical_keeps_goal_column() {
        let mut d = doc("abc|d\nx\nabcdef");
        let s = vertical(&d, &st(), false, 1);
        d.set_sels(s);
        assert_eq!(show(&d), "abcd\nx|\nabcdef");
        let s = vertical(&d, &st(), false, 1);
        d.set_sels(s);
        assert_eq!(show(&d), "abcd\nx\nabc|def");
        assert_eq!(run_sels("ab|c", |d| vertical(d, &st(), false, -1)), "ab|c");
        assert_eq!(run_sels("a|b\ncd", |d| vertical(d, &st(), true, 1)), "a«b\nc»d");
    }

    #[test]
    fn words() {
        assert_eq!(run_sels("|foo bar", |d| word_right(d, false)), "foo| bar");
        assert_eq!(run_sels("foo| bar", |d| word_right(d, false)), "foo bar|");
        assert_eq!(run_sels("foo|.bar", |d| word_right(d, false)), "foo.|bar");
        assert_eq!(run_sels("foo bar|", |d| word_left(d, false)), "foo |bar");
        assert_eq!(run_sels("ab|\ncd", |d| word_right(d, false)), "ab\n|cd");
        assert_eq!(run_sels("ab\n|cd", |d| word_left(d, false)), "ab|\ncd");
        assert_eq!(run_sels("|foo bar", |d| word_right(d, true)), "«foo» bar");
    }

    #[test]
    fn smart_home_and_end() {
        assert_eq!(run_sels("    fo|o", |d| line_start(d, false)), "    |foo");
        assert_eq!(run_sels("    |foo", |d| line_start(d, false)), "|    foo");
        assert_eq!(run_sels("|    foo", |d| line_start(d, false)), "    |foo");
        assert_eq!(run_sels("f|oo\nbar", |d| line_end(d, false)), "foo|\nbar");
    }

    #[test]
    fn document_bounds() {
        assert_eq!(run_sels("ab\nc|d", |d| doc_start(d, false)), "|ab\ncd");
        assert_eq!(run_sels("a|b\ncd", |d| doc_end(d, true)), "a«b\ncd»");
        assert_eq!(run_sels("a|b", select_all), "«ab»");
    }

    #[test]
    fn multi_caret_moves_all() {
        assert_eq!(run_sels("a|b\nc|d", |d| right(d, false)), "ab|\ncd|");
    }
}
