//! Complete Statement (`Ctrl+Shift+Enter`, Spec 12.1): finishes the caret's line – closing
//! parentheses, `;`, a `{ }` block, Python's `:` – and opens a new line below.

use crate::Settings;
use crate::brackets;
use crate::document::{Document, Edit};
use crate::lang::Lang;
use crate::lexer::{LexState, Tok, lex_line};
use crate::selection::{Selection, Selections};
use crate::text::{line_end, line_start, line_string};
use crate::transaction::{Change, Transaction};
use ropey::Rope;

/// Statements that take a block after their condition.
const BLOCK_WORDS: [&str; 4] = ["if", "while", "for", "switch"];
/// Python lines that end with `:`.
const PY_WORDS: [&str; 12] =
    ["if", "elif", "else", "for", "while", "def", "class", "try", "except", "finally", "with", "async"];
/// Definitions that start a function wherever they stand.
const FN_WORDS: [&str; 3] = ["fn", "func", "function"];
const TYPE_WORDS: [&str; 4] = ["struct", "union", "enum", "class"];
/// Other heads of a block without `;` after it (`impl Foo`, `interface Shape`); no words of C.
const HEAD_WORDS: [&str; 7] = ["class", "interface", "enum", "namespace", "trait", "impl", "match"];
/// What may stand before `class`, `struct` … in Java, JavaScript, TypeScript and Rust.
const MODIFIERS: [&str; 10] =
    ["public", "private", "protected", "static", "abstract", "final", "sealed", "export", "default", "pub"];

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
    /// `case 1` / `default`: `:` and a line at the same indent.
    Label,
}

pub fn complete_statement(doc: &Document, st: &Settings) -> Edit {
    let rope = doc.rope();
    let list = brackets::scan(rope, doc.lang);
    // Once for all carets: per caret line from the top would be quadratic (column selection).
    let states = crate::lexer::line_states(doc.lang, rope);
    // One change per line, even with several carets on it.
    let line_of = |s: &crate::Selection| rope.char_to_line(s.head);
    let mut lines: Vec<usize> = doc.sels().ranges().iter().map(line_of).collect();
    lines.sort_unstable();
    lines.dedup();
    let primary = line_of(&doc.sels().primary());
    let (mut changes, mut carets, mut delta) = (Vec::new(), Vec::new(), 0isize);
    for &line in &lines {
        let (c, off) = finish_line(rope, doc.lang, st, &list, states[line], line);
        carets.push(Selection::caret((c.from as isize + delta + off) as usize));
        delta += c.text.chars().count() as isize - (c.to - c.from) as isize;
        changes.push(c);
    }
    let main = lines.iter().position(|&l| l == primary).unwrap_or(0);
    Edit::new(Transaction::new(rope, changes), Selections::new(carets, main))
}

/// The change that finishes `line` and the caret's offset in its new text.
/// `state` is the lexer state where the line starts.
fn finish_line(
    rope: &Rope,
    lang: Lang,
    st: &Settings,
    list: &[(usize, char)],
    state: LexState,
    line: usize,
) -> (Change, isize) {
    let (ls, le) = (line_start(rope, line), line_end(rope, line));
    let chars: Vec<char> = line_string(rope, line).chars().collect();
    let (spans, next) = lex_line(lang, &chars.iter().collect::<String>(), state);
    // A macro's continuation line, or a line whose string or comment goes on: no `;` or block.
    let carried = state == LexState::Preproc || matches!(next, LexState::Str(_) | LexState::LineComment);
    // Marked in one pass: searching all spans per char of a long comment took quadratic time.
    let mut in_comment = vec![false; chars.len()];
    for sp in spans.iter().filter(|sp| sp.tok == Tok::Comment) {
        for slot in in_comment.iter_mut().take(sp.end).skip(sp.start) {
            *slot = true;
        }
    }
    let comment = |i: usize| in_comment[i];
    let code_end = (0..chars.len()).rev().find(|&i| !chars[i].is_whitespace() && !comment(i)).map_or(0, |i| i + 1);
    let balance = |open: char, close: char| -> usize {
        let n: i32 = spans
            .iter()
            .filter(|sp| sp.tok == Tok::Punct && sp.end <= code_end)
            .map(|sp| match chars[sp.start] {
                c if c == open => 1,
                c if c == close => -1,
                _ => 0,
            })
            .sum();
        n.max(0) as usize
    };
    let code: String = chars[..code_end].iter().collect();
    // Missing `)` first; a `{` left open by an initializer (`= {1, 2`) closes too, a block's does not.
    let parens = ")".repeat(balance('(', ')'));
    let braces = if code.trim_end().ends_with('{') { String::new() } else { "}".repeat(balance('{', '}')) };
    let code = format!("{code}{parens}{braces}");
    let trailing: String = chars[code_end..].iter().collect();
    let indent: String = chars.iter().take_while(|c| **c == ' ' || **c == '\t').collect();
    let unit = if indent.contains('\t') || lang.id == "go" { "\t".to_string() } else { st.indent_unit.clone() };
    let finish = if carried {
        Finish::Nothing
    } else if lang.id == "python" {
        // `if x: return` has its `:` and its body already.
        let mut depth = 0i32;
        let one_line = spans.iter().filter(|sp| sp.tok == Tok::Punct && sp.start + 1 < code_end).any(|sp| {
            match chars[sp.start] {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
            chars[sp.start] == ':' && depth == 0 && chars[sp.start + 1] != '='
        });
        if one_line { Finish::Nothing } else { python(code.trim()) }
    } else if c_like(lang) {
        let brace = ls + code.chars().count().saturating_sub(1);
        let depth = depth_at(list, ls);
        // Where the first `(…)` ends: for `if (x) f()` before the end of the code.
        let mut open = 0i32;
        let condition_end = spans.iter().filter(|sp| sp.tok == Tok::Punct).find(|sp| {
            open += match chars[sp.start] {
                '(' => 1,
                ')' => -1,
                _ => return false,
            };
            open == 0
        });
        let only_condition = condition_end.is_none_or(|sp| sp.end == code_end);
        c_finish(lang, code.trim(), depth, only_condition, || brackets::matching(list, brace).is_some())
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
        Finish::Label => (format!("{code}:{trailing}\n{indent}"), None),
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
    (Change { from: ls, to: le, text }, caret)
}

/// Languages with C's braces, parentheses and (except Go) semicolons.
fn c_like(lang: Lang) -> bool {
    matches!(lang.id, "c" | "cpp" | "java" | "javascript" | "typescript" | "rust" | "go")
}

fn words(code: &str) -> Vec<&str> {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect()
}

/// `only_condition`: nothing follows the first `(…)` of the line.
fn c_finish(lang: Lang, code: &str, depth: i32, only_condition: bool, closed: impl FnOnce() -> bool) -> Finish {
    if code.is_empty() || code.starts_with(['#', '@']) {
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
    // Conditions without parentheses (Go, Rust) take a block as they are.
    let bare = matches!(lang.id, "go" | "rust");
    if w1 == "while" && after_brace.is_some() {
        return if ends(';') { Finish::Nothing } else { Finish::Statement };
    }
    let conditional = BLOCK_WORDS.contains(&w1) || (w1 == "else" && w2 == "if");
    if conditional {
        // `if (x) return 1` and `if (x) f()` are statements; a block only after the condition.
        if (ends(')') && only_condition) || (bare && !ends(';') && !ends('}')) {
            return Finish::Block { semicolon: false };
        }
    }
    if lang.id != "c" && other_head(lang, rest, &w, depth) {
        return Finish::Block { semicolon: false };
    }
    if rest == "else" || rest == "do" {
        return Finish::Block { semicolon: false };
    }
    if (w1 == "case" || w1 == "default") && !ends(':') && !ends(';') {
        return Finish::Label;
    }
    // A type head is `struct name` (`typedef struct name`), nothing more: `struct node *p = q`
    // and `struct node n` declare variables.
    let head_words = if w1 == "typedef" { 3 } else { 2 };
    let typed = (TYPE_WORDS.contains(&w1) || (w1 == "typedef" && TYPE_WORDS.contains(&w2)))
        && (w.len() <= head_words || w1 == "class")
        && rest.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ' ' || c == ':');
    if typed {
        return Finish::Block { semicolon: matches!(lang.id, "c" | "cpp") };
    }
    let function = w.iter().take(3).any(|x| FN_WORDS.contains(x))
        || (depth == 0 && matches!(lang.id, "c" | "cpp") && !code.contains('='));
    if ends(')') && function && !conditional {
        return Finish::Block { semicolon: false };
    }
    // `int a[] = {1, 2}` still needs its `;`.
    if ends('}') && code.contains('=') {
        return Finish::Statement;
    }
    if [';', '}', ',', ':'].iter().any(|&c| ends(c)) {
        return Finish::Nothing;
    }
    Finish::Statement
}

/// Heads of a block that C does not have: `try`, `catch (…)`, `public class Foo`, `impl Foo`,
/// `type T struct`, a Java method.
fn other_head(lang: Lang, code: &str, w: &[&str], depth: i32) -> bool {
    let word = |i: usize| w.get(i).copied().unwrap_or("");
    let java = lang.id == "java";
    match code {
        "try" | "finally" => return !matches!(lang.id, "go" | "rust"),
        "catch" => return matches!(lang.id, "javascript" | "typescript"),
        "loop" | "unsafe" => return lang.id == "rust",
        "select" => return lang.id == "go",
        _ => {}
    }
    if code.ends_with([';', '}', ',', ':']) || code.contains('=') {
        return false;
    }
    if word(0) == "catch" || (java && depth == 1 && word(0) != "super") {
        return code.ends_with(')');
    }
    if lang.id == "go" {
        return word(0) == "type" && matches!(w.last(), Some(&("struct" | "interface")));
    }
    let head = w.iter().copied().find(|x| !MODIFIERS.contains(x)).unwrap_or("");
    let own = match head {
        "impl" | "trait" | "match" => lang.id == "rust",
        "interface" => java || lang.id == "typescript",
        "namespace" => matches!(lang.id, "cpp" | "typescript"),
        // With `struct` and C++'s `class` the caller deals (`;` after the block).
        _ => lang.id != "cpp",
    };
    own && HEAD_WORDS.contains(&head) && w.len() > 1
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

/// Open `{` before `pos` (0: top level); `list` is the bracket list of the text.
fn depth_at(list: &[(usize, char)], pos: usize) -> i32 {
    list[..list.partition_point(|b| b.0 < pos)]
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
    fn declarations_and_one_line_bodies_are_statements() {
        let f = |s: &str| c(&format!("int main() {{\n{s}|\n}}"));
        let done = |s: &str| format!("int main() {{\n{s};\n    |\n}}");
        for s in [
            "    struct node *p = head",
            "    enum color c = RED",
            "    struct node n",
            "    if (x) return 1",
            "    for (i = 0; i < n; i++) sum += i",
            "    while (n > 0) n--",
            "    int a[] = {1, 2}",
        ] {
            assert_eq!(f(s), done(s), "{s}");
        }
        assert_eq!(f("    struct point p = {1, 2"), done("    struct point p = {1, 2}"), "missing }} first");
        assert_eq!(c("struct list {\n    struct node *next|\n};"), "struct list {\n    struct node *next;\n    |\n};");
        assert_eq!(f("    case 1"), "int main() {\n    case 1:\n    |\n}");
        assert_eq!(f("    default"), "int main() {\n    default:\n    |\n}");
    }

    #[test]
    fn review_macro_continuations_and_continued_strings_get_no_semicolon() {
        assert_eq!(c("#define M(x) \\\n    foo(x)|\nint y;"), "#define M(x) \\\n    foo(x)\n    |\nint y;");
        assert_eq!(c("#define M(x) \\\n    foo(x) \\|\n    + 1\n"), "#define M(x) \\\n    foo(x) \\\n    |\n    + 1\n");
        assert_eq!(c("    s = \"ab\\|\ncd\";\n"), "    s = \"ab\\\n    |\ncd\";\n");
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
        assert_eq!(c("    x = f(1|, 2|"), "    x = f(1, 2);\n    |", "two carets on one line: once");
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
