//! Introduce Constant (Spec 13.2): the literal at the caret, its other places and where the new
//! `#define` goes.

use crate::lexer::{Lang, LexState, Tok, lex_line};
use crate::text::{is_word_char, line_start, line_string, unary_operator};
use ropey::Rope;

/// Literal tokens (numbers, strings, characters) outside comments and preprocessor lines.
fn literals(rope: &Rope, lang: Lang) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut state = LexState::Normal;
    for line in 0..rope.len_lines() {
        let text = line_string(rope, line);
        let (spans, next) = lex_line(lang, &text, state);
        state = next;
        if text.trim_start().starts_with('#') {
            continue;
        }
        let ls = line_start(rope, line);
        out.extend(
            spans.iter().filter(|s| matches!(s.tok, Tok::Number | Tok::String)).map(|s| (ls + s.start, ls + s.end)),
        );
    }
    out
}

/// The literal to turn into a constant: the selection when it is one literal (a `-` before a
/// number allowed), else the literal at the caret.
pub fn literal_at(rope: &Rope, lang: Lang, from: usize, to: usize) -> Option<(usize, usize)> {
    let list = literals(rope, lang);
    if from == to {
        return list.into_iter().find(|&(a, b)| a <= from && from <= b);
    }
    let text = rope.slice(from..to).to_string();
    let lead = text.len() - text.trim_start().len();
    let (a, b) = (from + text[..lead].chars().count(), from + text.trim_end().chars().count());
    let minus = a < b && rope.char(a) == '-';
    if minus && !unary_operator(rope, a) {
        return None; // `a-10`: a subtraction
    }
    let start = if minus { a + 1 } else { a };
    list.contains(&(start, b)).then_some((a, b))
}

/// Every place of the literal `lit` (as a whole token; with its `-`).
pub fn occurrences(rope: &Rope, lang: Lang, lit: &str) -> Vec<(usize, usize)> {
    let (minus, body) = match lit.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, lit),
    };
    literals(rope, lang)
        .into_iter()
        .filter(|&(a, b)| rope.slice(a..b) == body)
        // `L"ab"`, `u8"ab"`: a prefix makes another literal.
        .filter(|&(a, _)| a == 0 || !is_word_char(rope.char(a - 1)))
        .filter_map(|(a, b)| {
            let sign = a > 0 && rope.char(a - 1) == '-' && unary_operator(rope, a - 1);
            match (minus, sign) {
                (true, true) => Some((a - 1, b)),
                (true, false) => None,
                // `-10` is a different value than `10` (but `a-10` holds a 10).
                (false, true) => None,
                (false, false) => Some((a, b)),
            }
        })
        .collect()
}

/// Where `#define` lines go: after the last preprocessor line of the block of preprocessor
/// lines, comments and blank lines at the start of the file; else at the very start.
pub fn define_at(rope: &Rope) -> usize {
    let mut at = 0;
    let mut in_comment = false;
    let mut continued = false;
    for line in 0..rope.len_lines() {
        let text = line_string(rope, line);
        let t = text.trim();
        let directive = continued || t.starts_with('#');
        continued = directive && t.ends_with('\\');
        if in_comment {
            in_comment = !t.contains("*/");
        } else if directive {
            at = if line + 1 < rope.len_lines() { line_start(rope, line + 1) } else { rope.len_chars() };
        } else if t.starts_with("/*") {
            in_comment = !t.contains("*/");
        } else if !(t.is_empty() || t.starts_with("//")) {
            break;
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "#include <stdio.h>\n#define N 3\n\n// 10 Punkte\nint main(void) {\n    int a = 10, b = -10;\n    puts(\"hallo\");\n    return a + 10 + 100;\n}\n";

    fn at(text: &str, s: &str) -> usize {
        Rope::from_str(text).byte_to_char(text.find(s).unwrap())
    }

    #[test]
    fn literal_at_caret_or_selection() {
        let r = Rope::from_str(T);
        let p = at(T, "10,");
        assert_eq!(literal_at(&r, Lang::C, p + 1, p + 1), Some((p, p + 2)));
        let s = at(T, "\"hallo\"");
        assert_eq!(literal_at(&r, Lang::C, s, s + 7), Some((s, s + 7)));
        let m = at(T, "-10");
        assert_eq!(literal_at(&r, Lang::C, m, m + 3), Some((m, m + 3)));
        assert_eq!(literal_at(&r, Lang::C, p, p + 4), None, "more than a literal");
        let x = at(T, "main");
        assert_eq!(literal_at(&r, Lang::C, x, x), None);
    }

    #[test]
    fn occurrences_are_whole_tokens_outside_comments_and_directives() {
        let r = Rope::from_str(T);
        let ten: Vec<String> =
            occurrences(&r, Lang::C, "10").iter().map(|&(a, b)| format!("{a}:{}", r.slice(a..b))).collect();
        assert_eq!(ten.len(), 2, "not in the comment, not -10, not 100: {ten:?}");
        assert_eq!(occurrences(&r, Lang::C, "-10").len(), 1);
        assert_eq!(occurrences(&r, Lang::C, "3").len(), 0, "not in #define");
    }

    #[test]
    fn defines_go_after_the_leading_directives() {
        assert_eq!(define_at(&Rope::from_str(T)), at(T, "\n// 10"), "the blank line after the directives");
        let guard = "#ifndef A_H\n#define A_H\n\nint f(void);\n#endif\n";
        assert_eq!(define_at(&Rope::from_str(guard)), "#ifndef A_H\n#define A_H\n".len());
        assert_eq!(define_at(&Rope::from_str("/* c\n */\nint x;\n")), 0);
    }

    #[test]
    fn review_binary_minus_prefixes_and_macro_continuations() {
        let t = "int y = a-10; int z = -10; int w = 2 - 10;\nint v(void) { return -10; }\n";
        let r = Rope::from_str(t);
        assert_eq!(occurrences(&r, Lang::C, "-10").len(), 2, "only the signs");
        assert_eq!(occurrences(&r, Lang::C, "10").len(), 2, "a-10 and 2 - 10 hold a 10");
        let m = at(t, "-10;");
        assert_eq!(literal_at(&r, Lang::C, m, m + 3), None, "a binary minus is no sign");
        let p = "char *s = L\"ab\"; char *u = \"ab\";\n";
        assert_eq!(occurrences(&Rope::from_str(p), Lang::C, "\"ab\"").len(), 1, "L\"ab\" is another literal");
        let mac = "#define M(a) \\\n    ((a) + 10)\nint x;\n";
        assert_eq!(define_at(&Rope::from_str(mac)), at(mac, "int x"));
    }
}
