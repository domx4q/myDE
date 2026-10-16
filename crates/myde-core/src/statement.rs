//! Complete Statement (`Ctrl+Shift+Enter`, Spec 12.1): finishes the caret's line – closing
//! parentheses, `;`, a `{ }` block, Python's `:` – and opens a new line below.

use crate::Settings;
use crate::brackets;
use crate::document::{Document, Edit};
use crate::edit::per_sel;
use crate::lang::Lang;
use crate::lexer::{LexState, Tok, lex_line};
use crate::text::{line_end, line_start, line_string};
use crate::transaction::Change;
use ropey::Rope;

/// Statements that take a block after their condition.
const BLOCK_WORDS: [&str; 4] = ["if", "while", "for", "switch"];
/// Python lines that end with `:`.
const PY_WORDS: [&str; 11] = ["if", "elif", "else", "for", "while", "def", "class", "try", "except", "finally", "with"];
/// Definitions that start a function wherever they stand.
const FN_WORDS: [&str; 3] = ["fn", "func", "function"];
const TYPE_WORDS: [&str; 4] = ["struct", "union", "enum", "class"];

/// What the line needs.
enum Finish {
    /// Already complete: only the new line.
    Nothing,
    /// `;` (or nothing in Go) after the code.
    Statement,
    /// ` {`, an indented line, `}` (with `;` after a C type).
    Block { semicolon: bool },
    /// The line ends with `{`: a line inside it, and `}` when nothing closes it yet.
    Inside { close: bool },
    /// Python: `:` and an indented line.
    Colon,
}

pub fn complete_statement(doc: &Document, st: &Settings) -> Edit {
    let lang = doc.lang;
    let list = brackets::scan(doc.rope(), lang);
    per_sel(doc, |rope, s| {
        let line = rope.char_to_line(s.head);
        let (ls, le) = (line_start(rope, line), line_end(rope, line));
        let chars: Vec<char> = line_string(rope, line).chars().collect();
        let (spans, _) = lex_line(lang, &chars.iter().collect::<String>(), state_at(rope, lang, line));
        let comment = |i: usize| spans.iter().any(|sp| sp.tok == Tok::Comment && sp.start <= i && i < sp.end);
        let code_end = (0..chars.len()).rev().find(|&i| !chars[i].is_whitespace() && !comment(i)).map_or(0, |i| i + 1);
        let open: i32 = spans
            .iter()
            .filter(|sp| sp.tok == Tok::Punct && sp.end <= code_end)
            .map(|sp| match chars[sp.start] {
                '(' => 1,
                ')' => -1,
                _ => 0,
            })
            .sum();
        let code: String = chars[..code_end].iter().collect();
        let code = format!("{code}{}", ")".repeat(open.max(0) as usize));
        let trailing: String = chars[code_end..].iter().collect();
        let indent: String = chars.iter().take_while(|c| **c == ' ' || **c == '\t').collect();
        let unit = if indent.contains('\t') || lang.id == "go" { "\t".to_string() } else { st.indent_unit.clone() };
        let finish = if lang.id == "python" {
            python(code.trim())
        } else if c_like(lang) {
            let brace = ls + code.chars().count().saturating_sub(1);
            let depth = depth_at(rope, lang, line);
            c_finish(lang, code.trim(), depth, || brackets::matching(&list, brace).is_some())
        } else {
            Finish::Nothing
        };
        let inner = format!("{indent}{unit}");
        let (text, caret) = match finish {
            Finish::Nothing => {
                let t: String = chars.iter().collect();
                (format!("{t}\n{indent}"), None)
            }
            Finish::Statement => {
                let semi = if lang.id == "go" { "" } else { ";" };
                (format!("{code}{semi}{trailing}\n{indent}"), None)
            }
            Finish::Colon => (format!("{code}:{trailing}\n{inner}"), None),
            Finish::Inside { close: false } => (format!("{code}{trailing}\n{inner}"), None),
            Finish::Inside { close: true } => {
                let head = format!("{code}{trailing}\n{inner}");
                (format!("{head}\n{indent}}}"), Some(head.chars().count()))
            }
            Finish::Block { semicolon } => {
                let head = format!("{code} {{{trailing}\n{inner}");
                let semi = if semicolon { ";" } else { "" };
                (format!("{head}\n{indent}}}{semi}"), Some(head.chars().count()))
            }
        };
        let caret = caret.unwrap_or(text.chars().count()) as isize;
        (Change { from: ls, to: le, text }, caret, caret)
    })
}

/// Languages with C's braces, parentheses and (except Go) semicolons.
fn c_like(lang: Lang) -> bool {
    matches!(lang.id, "c" | "cpp" | "java" | "javascript" | "typescript" | "rust" | "go")
}

fn words(code: &str) -> Vec<&str> {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect()
}

fn c_finish(lang: Lang, code: &str, depth: i32, closed: impl FnOnce() -> bool) -> Finish {
    if code.is_empty() || code.starts_with('#') {
        return Finish::Nothing;
    }
    if code.ends_with('{') {
        return Finish::Inside { close: !closed() };
    }
    // `} else if (…)` reads like `else if (…)`; but `} while (…)` ends a do-while.
    let after_brace = code.strip_prefix('}').map(str::trim_start);
    let rest = after_brace.unwrap_or(code);
    let w = words(rest);
    let (w1, w2) = (w.first().copied().unwrap_or(""), w.get(1).copied().unwrap_or(""));
    let ends = |c: char| code.ends_with(c);
    if w1 == "while" && after_brace.is_some() {
        return if ends(';') { Finish::Nothing } else { Finish::Statement };
    }
    if BLOCK_WORDS.contains(&w1) || (w1 == "else" && w2 == "if") {
        return if ends(';') { Finish::Nothing } else { Finish::Block { semicolon: false } };
    }
    if rest == "else" || rest == "do" {
        return Finish::Block { semicolon: false };
    }
    let typed = TYPE_WORDS.contains(&w1) || (w1 == "typedef" && TYPE_WORDS.contains(&w2));
    if typed && !code.contains('(') && !ends(';') {
        return Finish::Block { semicolon: matches!(lang.id, "c" | "cpp") };
    }
    let function = w.iter().take(3).any(|x| FN_WORDS.contains(x)) || (depth == 0 && matches!(lang.id, "c" | "cpp"));
    if ends(')') && function {
        return Finish::Block { semicolon: false };
    }
    if [';', '}', ',', ':'].iter().any(|&c| ends(c)) {
        return Finish::Nothing;
    }
    Finish::Statement
}

fn python(code: &str) -> Finish {
    if code.is_empty() || code.starts_with('#') {
        return Finish::Nothing;
    }
    if code.ends_with(':') {
        return Finish::Inside { close: false };
    }
    let w1 = words(code).first().copied().unwrap_or("");
    if PY_WORDS.contains(&w1) { Finish::Colon } else { Finish::Nothing }
}

/// The lexer state where `line` starts (inside a block comment, a string …).
fn state_at(rope: &Rope, lang: Lang, line: usize) -> LexState {
    let mut state = LexState::Normal;
    for l in 0..line {
        state = lex_line(lang, &line_string(rope, l), state).1;
    }
    state
}

/// Open `{` before `line` (0: top level).
fn depth_at(rope: &Rope, lang: Lang, line: usize) -> i32 {
    if line == 0 {
        return 0;
    }
    brackets::scan_lines(rope, lang, 0, line - 1, LexState::Normal)
        .iter()
        .map(|b| match b.1 {
            '{' => 1,
            '}' => -1,
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{run_in, st};

    fn c(s: &str) -> String {
        run_in("t.c", s, |d| Some(complete_statement(d, &st())))
    }

    #[test]
    fn statements_get_a_semicolon_and_a_new_line() {
        assert_eq!(c("int main() {\n    int x = 1|\n}"), "int main() {\n    int x = 1;\n    |\n}");
        assert_eq!(
            c("int main() {\n    printf(\"a;b\"|\n}"),
            "int main() {\n    printf(\"a;b\");\n    |\n}",
            "missing ) first; ; in a string counts not"
        );
        assert_eq!(c("void g() {\n    f(g(1|\n}"), "void g() {\n    f(g(1));\n    |\n}");
        assert_eq!(c("    x = 2; |\n"), "    x = 2; \n    |\n", "already complete: only the new line");
        assert_eq!(c("    x++ // count|\n"), "    x++; // count\n    |\n", "the comment stays behind");
        assert_eq!(c("#include <stdio.h>|"), "#include <stdio.h>\n|");
        assert_eq!(c("    |"), "    \n    |");
        assert_eq!(c("    // just a comment|"), "    // just a comment\n    |");
    }

    #[test]
    fn control_statements_get_a_block() {
        assert_eq!(c("int f() {\n    if (x > 0|\n}"), "int f() {\n    if (x > 0) {\n        |\n    }\n}");
        assert_eq!(c("    while (n--)|"), "    while (n--) {\n        |\n    }");
        assert_eq!(c("    for (i = 0; i < n; i++|"), "    for (i = 0; i < n; i++) {\n        |\n    }");
        assert_eq!(c("    } else if (y|"), "    } else if (y) {\n        |\n    }");
        assert_eq!(c("    else|"), "    else {\n        |\n    }");
        assert_eq!(c("    do|"), "    do {\n        |\n    }");
        assert_eq!(c("    } while (x|"), "    } while (x);\n    |", "the end of do-while is a statement");
        assert_eq!(c("    if (x) // why|"), "    if (x) { // why\n        |\n    }");
    }

    #[test]
    fn headers_get_a_block() {
        assert_eq!(c("int main(void|"), "int main(void) {\n    |\n}", "function head at top level");
        assert_eq!(c("struct point|"), "struct point {\n    |\n};");
        assert_eq!(c("typedef enum color|"), "typedef enum color {\n    |\n};");
        assert_eq!(c("struct node *make(int v|"), "struct node *make(int v) {\n    |\n}", "a function, not a struct");
        assert_eq!(
            c("int main() {\n    run(x)|\n}"),
            "int main() {\n    run(x);\n    |\n}",
            "a call inside a function"
        );
    }

    #[test]
    fn an_open_brace_gets_its_partner_once() {
        assert_eq!(c("    if (x) {|"), "    if (x) {\n        |\n    }");
        assert_eq!(c("    if (x) {|\n    }"), "    if (x) {\n        |\n    }", "closed already");
    }

    #[test]
    fn caret_anywhere_on_the_line_and_several_carets() {
        assert_eq!(c("    int |x = 1\n"), "    int x = 1;\n    |\n");
        assert_eq!(c("a = 1|\nb = 2|\n"), "a = 1;\n|\nb = 2;\n|\n");
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_gets_a_colon() {
        let py = |s: &str| run_in("t.py", s, |d| Some(complete_statement(d, &st())));
        assert_eq!(py("if x > 0|"), "if x > 0:\n    |");
        assert_eq!(py("def f(a, b|"), "def f(a, b):\n    |");
        assert_eq!(py("    else|"), "    else:\n        |");
        assert_eq!(py("x = 1|"), "x = 1\n|");
    }

    #[cfg(feature = "lang-go")]
    #[test]
    fn go_gets_no_semicolon() {
        let go = |s: &str| run_in("t.go", s, |d| Some(complete_statement(d, &st())));
        assert_eq!(go("\tfmt.Println(x|"), "\tfmt.Println(x)\n\t|");
        assert_eq!(go("\tif x > 0|"), "\tif x > 0 {\n\t\t|\n\t}");
    }
}
