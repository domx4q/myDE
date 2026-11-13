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

/// A word stands right before the literal at `a`: a prefix (`L"ab"`, `u8"ab"`).
fn prefixed(rope: &Rope, a: usize) -> bool {
    a > 0 && is_word_char(rope.char(a - 1))
}

/// The literal to turn into a constant: the selection when it is one literal (a `-` before a
/// number allowed), else the literal at the caret.
pub fn literal_at(rope: &Rope, lang: Lang, from: usize, to: usize) -> Option<(usize, usize)> {
    // `L"ab"`, `u8"ab"`: without its prefix the literal would turn into `LWERT`.
    let list: Vec<(usize, usize)> = literals(rope, lang).into_iter().filter(|&(a, _)| !prefixed(rope, a)).collect();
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
        .filter(|&(a, _)| !prefixed(rope, a))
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

/// The directive word of a `#` line (`if`, `endif` …).
pub(crate) fn directive(t: &str) -> &str {
    let w = t.trim_start().strip_prefix('#').unwrap_or("").trim_start();
    &w[..w.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(w.len())]
}

/// Where `#define` lines go: after the last preprocessor line of the block of preprocessor
/// lines, comments and blank lines at the start of the file; else at the very start. Never inside
/// an `#if` group that ends before the code does (the name would be missing elsewhere); a header
/// guard, which holds the rest of the file, is fine.
pub fn define_at(rope: &Rope) -> usize {
    let lines = rope.len_lines();
    let mut in_comment = false;
    let mut continued = false;
    // Per line: a directive (its word, `""` for continuations), code, or neither.
    let mut kinds: Vec<Option<&str>> = Vec::with_capacity(lines);
    let mut code = vec![false; lines];
    let texts: Vec<String> = (0..lines).map(|l| line_string(rope, l)).collect();
    for (line, text) in texts.iter().enumerate() {
        let t = text.trim();
        let is_directive = continued || (!in_comment && t.starts_with('#'));
        kinds.push(is_directive.then(|| if continued { "" } else { directive(t) }));
        continued = is_directive && t.ends_with('\\');
        if in_comment || (t.starts_with("/*") && !is_directive) {
            // What follows the comment's end on this line (`/* x */ int a;`) may be code.
            let body = if in_comment { t } else { &t[2..] };
            match body.rfind("*/").map(|e| body[e + 2..].trim()) {
                Some(rest) if rest.starts_with("/*") => in_comment = !rest[2..].contains("*/"),
                Some(rest) => {
                    in_comment = false;
                    code[line] = !(rest.is_empty() || rest.starts_with("//"));
                }
                None => in_comment = true,
            }
        } else if !(is_directive || t.is_empty() || t.starts_with("//")) {
            code[line] = true;
        }
    }
    // A group holds the rest of the file when it has no `#else`/`#elif` and no code follows its `#endif`.
    let mut whole = vec![false; lines];
    let mut open: Vec<(usize, bool)> = Vec::new();
    for line in 0..lines {
        match kinds[line].unwrap_or("") {
            "if" | "ifdef" | "ifndef" => open.push((line, false)),
            "else" | "elif" | "elifdef" | "elifndef" => {
                if let Some(g) = open.last_mut() {
                    g.1 = true;
                }
            }
            "endif" => {
                if let Some((start, branched)) = open.pop() {
                    whole[start] = !branched && !code[line..].contains(&true);
                }
            }
            _ => {}
        }
    }
    let mut at = 0;
    let mut groups: Vec<usize> = Vec::new();
    for line in 0..lines {
        if code[line] {
            break;
        }
        match kinds[line] {
            None => continue,
            Some("if" | "ifdef" | "ifndef") => groups.push(line),
            Some("endif") => {
                groups.pop();
            }
            Some(_) => {}
        }
        if groups.iter().all(|&g| whole[g]) {
            at = if line + 1 < lines { line_start(rope, line + 1) } else { rope.len_chars() };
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
        // Code after a comment on the same line is code: the define must stay above it.
        assert_eq!(define_at(&Rope::from_str("/* cfg */ int limit = 10;\n#include <stdlib.h>\n")), 0);
        assert_eq!(define_at(&Rope::from_str("/* a\n */ int x = 10;\n#include <stdlib.h>\n")), 0);
        let two = "/* a */ /* b\n */\n#include <stdlib.h>\nint x;\n";
        assert_eq!(define_at(&Rope::from_str(two)), at(two, "int x"), "a second comment is no code");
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

    #[test]
    fn review_defines_stay_out_of_conditional_groups() {
        let t =
            "#include <stdio.h>\n#ifdef A\nint m = 1;\n#else\nint m = 2;\n#endif\nint main(void) { return m + 10; }\n";
        assert_eq!(define_at(&Rope::from_str(t)), at(t, "#ifdef"), "a define inside #ifdef A is missing without A");
        let cpp = "#ifndef A_H\n#define A_H\n#ifdef __cplusplus\nextern \"C\" {\n#endif\nint f(void);\n#ifdef __cplusplus\n}\n#endif\n#endif\n";
        assert_eq!(define_at(&Rope::from_str(cpp)), at(cpp, "#ifdef __cplusplus"), "in the guard, not in the C++ part");
        let all = "#if X\n#include <a.h>\n#endif\n#ifdef Y\nint y = 3;\n#endif\nint z = 4;\n";
        assert_eq!(define_at(&Rope::from_str(all)), at(all, "#ifdef Y"));
        let guard_else = "#ifndef A\n#define A 1\n#else\nint z = 3;\n#endif\n";
        assert_eq!(define_at(&Rope::from_str(guard_else)), 0, "a group with #else is no guard");
    }

    #[test]
    fn review_a_prefixed_literal_is_not_offered() {
        let p = "char *s = L\"ab\";\nint n = 10;\n";
        let r = Rope::from_str(p);
        let a = at(p, "\"ab\"");
        assert_eq!(literal_at(&r, Lang::C, a + 1, a + 1), None, "L\"ab\": `\"ab\"` alone would become `LWERT`");
        assert_eq!(literal_at(&r, Lang::C, a, a + 4), None);
        let n = at(p, "10");
        assert_eq!(literal_at(&r, Lang::C, n, n), Some((n, n + 2)));
    }
}
