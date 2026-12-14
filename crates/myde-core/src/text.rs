//! Line/column helpers over a rope (char indices, `\n` only).

use ropey::Rope;
use unicode_width::UnicodeWidthChar;

/// Letters, digits, `_`; also combining accents, so `ä` written as `a` + `\u{308}` is one word.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || ('\u{300}'..='\u{36f}').contains(&c)
}

pub fn last_line(rope: &Rope) -> usize {
    rope.len_lines() - 1
}

pub fn line_start(rope: &Rope, line: usize) -> usize {
    rope.line_to_char(line)
}

pub fn line_end(rope: &Rope, line: usize) -> usize {
    let start = rope.line_to_char(line);
    let s = rope.line(line);
    let mut len = s.len_chars();
    if len > 0 && s.char(len - 1) == '\n' {
        len -= 1;
    }
    start + len
}

pub fn line_string(rope: &Rope, line: usize) -> String {
    rope.slice(line_start(rope, line)..line_end(rope, line)).to_string()
}

pub fn indent_of(rope: &Rope, line: usize) -> String {
    rope.slice(line_start(rope, line)..line_end(rope, line)).chars().take_while(|c| *c == ' ' || *c == '\t').collect()
}

pub fn first_non_ws(rope: &Rope, line: usize) -> usize {
    line_start(rope, line) + indent_of(rope, line).chars().count()
}

/// How the editor draws a control character: `⎋` (U+238B, the Escape key's symbol) for ESC,
/// `⍰` (U+2370) for every other one. Both are in DejaVu Sans Mono, Debian's monospace font and
/// myde-gui's (the Control Pictures `␛` are not), and one cell wide like the `?` before; the text
/// keeps the char itself. None for other chars and for tab and line break.
pub fn control_picture(c: char) -> Option<char> {
    match c {
        '\t' | '\n' => None,
        '\u{1b}' => Some('\u{238b}'),
        c if c.is_control() => Some('\u{2370}'),
        _ => None,
    }
}

/// Display width of `c` when it starts at visual column `col`.
pub fn char_cols(c: char, col: usize, tab: usize) -> usize {
    if c == '\t' { tab - col % tab } else { UnicodeWidthChar::width(c).unwrap_or(1) }
}

/// `c` is drawn with the character before it (combining marks, emoji joiners). Invisible
/// characters on their own (zero width space, BOM) are not: one must be able to delete them.
fn joins_previous(c: char) -> bool {
    UnicodeWidthChar::width(c) == Some(0)
        && !matches!(c, '\0' | '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2060}' | '\u{feff}')
}

/// `pos` lies inside a character made of several code points (`e` + accent, a joined emoji).
fn inside_char(rope: &Rope, pos: usize) -> bool {
    let Some(prev) = pos.checked_sub(1).map(|i| rope.char(i)) else { return false };
    let Some(c) = rope.get_char(pos) else { return false };
    prev != '\n' && c != '\n' && (joins_previous(c) || prev == '\u{200d}')
}

/// The caret position after the character at `pos`.
pub fn next_char(rope: &Rope, pos: usize) -> usize {
    let len = rope.len_chars();
    let mut p = (pos + 1).min(len);
    while p < len && inside_char(rope, p) {
        p += 1;
    }
    p
}

/// The caret position before the character that ends at `pos`.
pub fn prev_char(rope: &Rope, pos: usize) -> usize {
    let mut p = pos.saturating_sub(1);
    while inside_char(rope, p) {
        p -= 1;
    }
    p
}

pub fn visual_col(rope: &Rope, pos: usize, tab: usize) -> usize {
    let line = rope.char_to_line(pos);
    let mut col = 0;
    for c in rope.slice(line_start(rope, line)..pos).chars() {
        col += char_cols(c, col, tab);
    }
    col
}

/// Word containing `pos` (or ending at it); empty range if none.
pub fn word_at(rope: &Rope, pos: usize) -> (usize, usize) {
    let len = rope.len_chars();
    let at = |i: usize| i < len && is_word_char(rope.char(i));
    if !at(pos) && !(pos > 0 && at(pos - 1)) {
        return (pos, pos);
    }
    let mut a = pos;
    while a > 0 && at(a - 1) {
        a -= 1;
    }
    let mut b = pos;
    while at(b) {
        b += 1;
    }
    (a, b)
}

/// Char position on `line` whose visual column is the largest one <= `target`.
pub fn pos_at_col(rope: &Rope, line: usize, target: usize, tab: usize) -> usize {
    let (start, end) = (line_start(rope, line), line_end(rope, line));
    let (mut col, mut pos) = (0, start);
    for c in rope.slice(start..end).chars() {
        let w = char_cols(c, col, tab);
        if col + w > target {
            break;
        }
        col += w;
        pos += 1;
    }
    pos
}

/// The operator at `pos` (`-`, `&`, `*`) is unary: before it stands nothing, an operator, an
/// opening bracket, a separator or `return`/`case`/`sizeof` – not a value.
pub fn unary_operator(rope: &Rope, pos: usize) -> bool {
    let mut p = pos;
    while p > 0 && rope.char(p - 1).is_whitespace() {
        p -= 1;
    }
    if p == 0 {
        return true;
    }
    let c = rope.char(p - 1);
    if is_word_char(c) {
        let mut q = p;
        while q > 0 && is_word_char(rope.char(q - 1)) {
            q -= 1;
        }
        return matches!(rope.slice(q..p).to_string().as_str(), "return" | "case" | "sizeof");
    }
    !matches!(c, ')' | ']' | '"' | '\'')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_pictures_take_one_cell() {
        for c in (0..=0x9f).filter_map(char::from_u32).filter(|c| c.is_control() && !matches!(c, '\t' | '\n')) {
            let p = control_picture(c).unwrap_or_else(|| panic!("{c:?}"));
            assert_eq!(UnicodeWidthChar::width(p), Some(1), "{c:?}");
        }
        assert_eq!(control_picture('\u{1b}'), Some('⎋'));
        assert_eq!(control_picture('\u{7f}'), Some('⍰'));
        for c in ['\t', '\n', '?', 'a', ' ', 'ä', '\u{a0}'] {
            assert_eq!(control_picture(c), None, "{c:?}");
        }
    }

    #[test]
    fn lines_and_indent() {
        let r = Rope::from_str("  ab\n\tc\n");
        assert_eq!(line_end(&r, 0), 4);
        assert_eq!(line_string(&r, 1), "\tc");
        assert_eq!(indent_of(&r, 0), "  ");
        assert_eq!(first_non_ws(&r, 1), 6);
        assert_eq!(last_line(&r), 2);
        assert_eq!(line_end(&r, 2), 8);
    }

    #[test]
    fn visual_columns_with_tabs() {
        let r = Rope::from_str("\tab\na\tb");
        assert_eq!(visual_col(&r, 1, 4), 4);
        assert_eq!(visual_col(&r, 6, 4), 4);
        assert_eq!(visual_col(&r, 7, 4), 5);
        assert_eq!(pos_at_col(&r, 0, 2, 4), 0);
        assert_eq!(pos_at_col(&r, 0, 5, 4), 2);
        assert_eq!(pos_at_col(&r, 1, 99, 4), 7);
    }

    #[test]
    fn word_at_positions() {
        let r = Rope::from_str("foo bar  x");
        assert_eq!(word_at(&r, 5), (4, 7));
        assert_eq!(word_at(&r, 3), (0, 3));
        assert_eq!(word_at(&r, 8), (8, 8));
    }
}
