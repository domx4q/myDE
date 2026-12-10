//! Top-level C symbols without a language server: functions, types, macros, globals, enum constants.
//! Broken code never panics; in doubt a symbol is missing.

use crate::lexer::{Lang, LexState, Tok, lex_line};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymKind {
    Function,
    /// A declaration without body; dropped when a definition exists.
    Prototype,
    Type,
    Macro,
    Global,
    EnumConst,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymKind,
    /// 0-based line and character column of the name.
    pub line: usize,
    pub col: usize,
}

struct T {
    text: String,
    tok: Tok,
    line: usize,
    col: usize,
}

fn is_name(t: &T) -> bool {
    matches!(t.tok, Tok::Ident | Tok::Function)
}

fn sym(t: &T, kind: SymKind) -> Symbol {
    Symbol { name: t.text.clone(), kind, line: t.line, col: t.col }
}

/// Code tokens without comments and preprocessor lines; `#define` names go to `out`.
fn tokens(text: &str, out: &mut Vec<Symbol>) -> Vec<T> {
    let mut state = LexState::Normal;
    let mut toks = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let continued = state == LexState::Preproc;
        let (spans, next) = lex_line(Lang::C, line, state);
        state = next;
        if continued {
            continue;
        }
        let mut words = spans.iter().filter(|s| s.tok != Tok::Comment).map(|s| T {
            text: chars[s.start..s.end].iter().collect(),
            tok: s.tok,
            line: ln,
            col: s.start,
        });
        if spans.first().is_some_and(|s| s.tok == Tok::Preproc) {
            let directive = words.next().map(|t| t.text.trim_start_matches('#').trim().to_string());
            if directive.as_deref() == Some("define") {
                if let Some(name) = words.next().filter(is_name) {
                    out.push(sym(&name, SymKind::Macro));
                }
            }
            continue;
        }
        toks.extend(words);
    }
    toks
}

/// Index of the `}` closing the `{` at `open`, or `toks.len()` when it is missing.
fn matching(toks: &[T], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate().skip(open) {
        match t.text.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    toks.len()
}

/// The name before the last top-level `(` of a statement (macro calls before it are skipped).
fn call_name<'a>(stmt: &[&'a T]) -> Option<&'a T> {
    let mut depth = 0usize;
    let mut name = None;
    for (i, t) in stmt.iter().enumerate() {
        match t.text.as_str() {
            "(" => {
                if depth == 0 && i > 0 && is_name(stmt[i - 1]) && !stmt[i - 1].text.starts_with("__") {
                    name = Some(stmt[i - 1]);
                }
                depth += 1;
            }
            ")" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    name
}

/// `( * name` – a function pointer.
fn pointer_name<'a>(stmt: &[&'a T]) -> Option<&'a T> {
    stmt.windows(3).find(|w| w[0].text == "(" && w[1].text == "*" && is_name(w[2])).map(|w| w[2])
}

fn is_tag(t: &T) -> bool {
    matches!(t.text.as_str(), "struct" | "union" | "enum")
}

/// A statement ended by `;` on the top level.
fn declaration(stmt: &[&T], out: &mut Vec<Symbol>) {
    let Some(first) = stmt.first() else { return };
    if first.text == "extern" {
        return;
    }
    if first.text == "typedef" {
        let name = pointer_name(stmt).or_else(|| {
            let mut depth = 0usize;
            let mut last = None;
            for t in stmt {
                match t.text.as_str() {
                    "[" | "(" => depth += 1,
                    "]" | ")" => depth = depth.saturating_sub(1),
                    _ if depth == 0 && matches!(t.tok, Tok::Ident | Tok::Function | Tok::Type) => last = Some(*t),
                    _ => {}
                }
            }
            last
        });
        if let Some(n) = name.filter(|n| n.text != "typedef") {
            out.push(sym(n, SymKind::Type));
        }
        return;
    }
    let eq = stmt.iter().position(|t| t.text == "=").unwrap_or(stmt.len());
    if stmt[..eq].iter().any(|t| t.text == "(") {
        match pointer_name(&stmt[..eq]) {
            Some(n) => out.push(sym(n, SymKind::Global)),
            None => {
                if let Some(n) = call_name(&stmt[..eq]) {
                    out.push(sym(n, SymKind::Prototype));
                }
            }
        }
        return;
    }
    // Declarators separated by top-level commas: the last name before `=` or `[`.
    let mut depth = 0usize;
    let mut seg: Vec<&T> = Vec::new();
    let flush = |seg: &mut Vec<&T>, out: &mut Vec<Symbol>| {
        let cut = seg.iter().position(|t| t.text == "=" || t.text == "[").unwrap_or(seg.len());
        if let Some(i) = seg[..cut].iter().rposition(|t| is_name(t)) {
            if !(i > 0 && is_tag(seg[i - 1])) {
                out.push(sym(seg[i], SymKind::Global));
            }
        }
        seg.clear();
    };
    // A `{` here is only the marker of a skipped body or initializer (its contents are gone).
    for t in stmt {
        match t.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                flush(&mut seg, out);
                continue;
            }
            _ => {}
        }
        seg.push(t);
    }
    flush(&mut seg, out);
}

pub fn scan(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let toks = tokens(text, &mut out);
    let mut stmt: Vec<&T> = Vec::new();
    let mut paren = 0usize;
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        if paren == 0 && t.text == "{" {
            let close = matching(&toks, i);
            // Only the tokens right before `{` decide (O(1); a missing `;` cannot glue functions together).
            let n = stmt.len();
            let tag = (n.saturating_sub(2)..n).rev().find(|&p| is_tag(stmt[p]));
            if let Some(p) = tag {
                // struct/union/enum body: the statement goes on (`} Point;`, `} origin;`).
                if let Some(name) = stmt.get(p + 1).filter(|n| is_name(n)) {
                    out.push(sym(name, SymKind::Type));
                }
                if stmt[p].text == "enum" {
                    let mut depth = 0usize;
                    let mut expect = true;
                    for e in toks.iter().take(close).skip(i + 1) {
                        match e.text.as_str() {
                            "(" | "{" | "[" => depth += 1,
                            ")" | "}" | "]" => depth = depth.saturating_sub(1),
                            "," if depth == 0 => expect = true,
                            _ if expect && depth == 0 && is_name(e) => {
                                out.push(sym(e, SymKind::EnumConst));
                                expect = false;
                            }
                            _ => expect = false,
                        }
                    }
                }
                stmt.push(t);
            } else if stmt.last().is_some_and(|s| s.text == "=") {
                stmt.push(t); // initializer list of a global
            } else {
                if stmt.first().is_none_or(|f| f.text != "typedef") {
                    if let Some(name) = call_name(&stmt) {
                        out.push(sym(name, SymKind::Function));
                    }
                }
                stmt.clear();
            }
            i = close + 1;
            continue;
        }
        match t.text.as_str() {
            "(" => paren += 1,
            ")" => paren = paren.saturating_sub(1),
            ";" if paren == 0 => {
                declaration(&stmt, &mut out);
                stmt.clear();
                i += 1;
                continue;
            }
            "}" if paren == 0 => {
                stmt.clear();
                i += 1;
                continue;
            }
            _ => {}
        }
        stmt.push(t);
        i += 1;
    }
    out.sort_by_key(|s| (s.line, s.col));
    out
}

/// First use of the name `word` in `lines` (not in strings, comments or `#include` lines) as
/// (line index, char column). Started at a function's first line it finds the declaration of a
/// local variable or parameter.
pub fn first_ident<'a>(lang: Lang, lines: impl IntoIterator<Item = &'a str>, word: &str) -> Option<(usize, usize)> {
    let want: Vec<char> = word.chars().collect();
    let mut state = LexState::Normal;
    for (n, line) in lines.into_iter().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let (spans, next) = lex_line(lang, line, state);
        state = next;
        let hit = spans.iter().find(|s| {
            matches!(s.tok, Tok::Ident | Tok::Function | Tok::Type | Tok::Text)
                && chars.get(s.start..s.end) == Some(&want)
        });
        if let Some(s) = hit {
            return Some((n, s.start));
        }
    }
    None
}

/// The scanner knows definitions in `lang`.
pub fn has_symbols(lang: Lang) -> bool {
    lang == Lang::C || !lang.definitions.is_empty() || lang.id == "shellscript"
}

/// Symbols of `text` in `lang`: the C scanner for C, otherwise the names after the words that
/// start a definition (`fn`, `def`, `class`, `func` …); shell functions also as `name() {`.
pub fn scan_lang(lang: Lang, text: &str) -> Vec<Symbol> {
    if lang == Lang::C {
        return scan(text);
    }
    let shell = lang.id == "shellscript";
    if lang.definitions.is_empty() && !shell {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut state = LexState::Normal;
    for (ln, line) in text.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let (spans, next) = lex_line(lang, line, state);
        state = next;
        let toks: Vec<T> = spans
            .iter()
            .filter(|s| !matches!(s.tok, Tok::Comment | Tok::String))
            .map(|s| T { text: chars[s.start..s.end].iter().collect(), tok: s.tok, line: ln, col: s.start })
            .collect();
        if shell && toks.len() >= 3 && is_name(&toks[0]) && toks[1].text == "(" && toks[2].text == ")" {
            out.push(sym(&toks[0], SymKind::Function));
            continue;
        }
        // SQL: `create table`, `CREATE TABLE IF NOT EXISTS x`.
        let fold = |w: &str| if lang.rules.case_insensitive { w.to_ascii_uppercase() } else { w.to_string() };
        let is_def = |t: &T| lang.definitions.contains(&fold(&t.text).as_str());
        let first = toks.first().map(|t| fold(&t.text)).unwrap_or_default();
        // `import type Foo`; `DROP TABLE x`, `GRANT … ON TABLE x` name what exists already.
        let uses = ["import", "DROP", "ALTER", "TRUNCATE", "GRANT", "REVOKE", "COMMENT", "EXECUTE", "LOCK", "ANALYZE"];
        if uses.contains(&first.as_str()) {
            continue;
        }
        if lang.id == "java" {
            out.extend(java_method(&toks));
        }
        // `*const u8` is a type.
        let pointer = |i: usize| i > 0 && toks[i - 1].text == "*";
        let Some(mut k) = (0..toks.len()).find(|&i| is_def(&toks[i]) && toks[i].tok != Tok::Punct && !pointer(i))
        else {
            continue;
        };
        let mut j = k + 1;
        // `pub const fn f`, `static mut X`, `enum class E`: the last definition word decides.
        while let Some(t) = toks.get(j) {
            if is_def(t) {
                k = j;
            } else if !["mut", "unsafe", "async"].contains(&t.text.as_str())
                && !(lang.rules.case_insensitive && ["IF", "NOT", "EXISTS"].contains(&fold(&t.text).as_str()))
            {
                break;
            }
            j += 1;
        }
        let bracket = toks.get(j).is_some_and(|t| t.text == "(");
        if bracket && lang.id == "cmake" {
            j += 1;
        }
        // `schema.table`
        while lang.rules.case_insensitive && toks.get(j + 1).is_some_and(|t| t.text == ".") {
            j += 2;
        }
        // Go method receiver: `func (r *T) Name(`.
        if bracket && lang.id == "go" {
            let mut depth = 0usize;
            while let Some(t) = toks.get(j) {
                j += 1;
                match t.text.as_str() {
                    "(" => depth += 1,
                    ")" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            // `f func(a int) error`: a function type, what follows is its result.
            if toks.get(j + 1).is_none_or(|t| t.text != "(") {
                continue;
            }
        }
        if let Some(t) = toks.get(j).filter(|t| is_name(t) || t.tok == Tok::Type) {
            let kind = match fold(&toks[k].text).as_str() {
                "fn" | "def" | "func" | "function" | "FUNCTION" | "PROCEDURE" | "TRIGGER" => SymKind::Function,
                "macro_rules!" | "macro" => SymKind::Macro,
                "const" | "static" => SymKind::Global,
                _ => SymKind::Type,
            };
            out.push(sym(t, kind));
        }
    }
    out
}

/// The method or constructor a Java line declares: its first call-like name, after a type or an
/// access word and not inside an expression.
fn java_method(toks: &[T]) -> Option<Symbol> {
    let open = toks.iter().position(|t| t.text == "(")?;
    let (name, before) = toks[..open].split_last().filter(|(t, _)| is_name(t))?;
    let last = before.last()?;
    let typed = is_name(last)
        || last.tok == Tok::Type
        || last.text == "]"
        || last.text == ">"
        || ["public", "protected", "private"].contains(&last.text.as_str());
    let expression = |t: &T| ["=", "return", "new", "record", "case", "&", "|", "+"].contains(&t.text.as_str());
    (typed && !before.iter().any(expression)).then(|| sym(name, SymKind::Function))
}

#[cfg(test)]
mod tests {
    use super::*;
    use SymKind::*;

    #[test]
    fn first_ident_skips_strings_comments_and_longer_names() {
        let src =
            ["int f(int n) {", "  /* sum */ char *s = \"sum\"; // sum", "  int sums = 0, sum = n;", "  return sum;"];
        assert_eq!(first_ident(Lang::C, src, "sum"), Some((2, 16)));
        assert_eq!(first_ident(Lang::C, src, "n"), Some((0, 10)));
        assert_eq!(first_ident(Lang::C, src, "fehlt"), None);
        // State carries over lines: a block comment spanning lines hides its words.
        assert_eq!(first_ident(Lang::C, ["/* x", "x */ int x;"], "x"), Some((1, 9)));
    }

    const SRC: &str = r#"#include <stdio.h>
#define MAX 10
#define SQUARE(x) ((x) * (x))
#define LONG_MACRO(a) \
    do { a; } while (0)
typedef unsigned int uint;
typedef struct { int x, y; } Point;
typedef int (*cmp_fn)(const void *, const void *);
struct node { struct node *next; };
union value { int i; float f; };
enum color { RED, GREEN = 2, BLUE };
static int counter = 0;
const char *names[] = { "a", "b" };
int a, *b = 0, c[3];
struct node head;
extern int shared;
int add(int a, int b);
static int helper(void) { return MAX; }
int add(int a, int b) { if (a) { return a + b; } return b; }
int (*handler)(int);
/* int commented_out(void) { } */
const char *text = "int fake(void) { }";
int main(void) {
    int local = 0;
    return local;
}
"#;

    #[test]
    fn finds_top_level_symbols() {
        let syms = scan(SRC);
        let got: Vec<(&str, SymKind, usize)> = syms.iter().map(|s| (s.name.as_str(), s.kind, s.line)).collect();
        assert_eq!(
            got,
            vec![
                ("MAX", Macro, 1),
                ("SQUARE", Macro, 2),
                ("LONG_MACRO", Macro, 3),
                ("uint", Type, 5),
                ("Point", Type, 6),
                ("cmp_fn", Type, 7),
                ("node", Type, 8),
                ("value", Type, 9),
                ("color", Type, 10),
                ("RED", EnumConst, 10),
                ("GREEN", EnumConst, 10),
                ("BLUE", EnumConst, 10),
                ("counter", Global, 11),
                ("names", Global, 12),
                ("a", Global, 13),
                ("b", Global, 13),
                ("c", Global, 13),
                ("head", Global, 14),
                ("add", Prototype, 16),
                ("helper", Function, 17),
                ("add", Function, 18),
                ("handler", Global, 19),
                ("text", Global, 21),
                ("main", Function, 22),
            ]
        );
    }

    #[test]
    fn columns_are_character_offsets() {
        let s = scan("/* ä */ int f(void) { }\n");
        assert_eq!((s[0].name.as_str(), s[0].line, s[0].col), ("f", 0, 12));
    }

    #[test]
    fn macro_call_before_a_function_does_not_steal_its_name() {
        let s = scan("DECLARE(x)\nint main(void) { return 0; }\n");
        assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["main"]);
    }

    #[test]
    fn a_missing_semicolon_after_an_initializer_loses_little_and_stays_fast() {
        let mut src = String::from("int counter = 5\n");
        for i in 0..5000 {
            src.push_str(&format!("int f{i}(void) {{ return {i}; }}\n"));
        }
        let start = std::time::Instant::now();
        let s = scan(&src);
        assert_eq!(s.iter().filter(|s| s.kind == Function).count(), 5000);
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
        let s = scan("int table[] = { 1, 2 };\nstruct p { int x; } origin = { 1 };\nint g(void) { }\n");
        let got: Vec<(&str, SymKind)> = s.iter().map(|s| (s.name.as_str(), s.kind)).collect();
        assert_eq!(got, vec![("table", Global), ("p", Type), ("origin", Global), ("g", Function)]);
    }

    #[test]
    fn broken_code_does_not_panic() {
        for src in
            ["int f( { ;; } } }", "}}}}", "struct {", "typedef ;", "enum { , , }", "int x = {", "#define", "a b c"]
        {
            let _ = scan(src);
        }
    }

    proptest::proptest! {
        #[test]
        fn never_panics(src in "[ -~\\n{}();,=*\\[\\]#äß]{0,200}") {
            let _ = scan(&src);
        }
    }

    #[allow(dead_code)]
    fn names_in(id: &str, text: &str) -> Vec<(String, SymKind, usize)> {
        let lang = crate::lang::all().into_iter().find(|l| l.id == id).unwrap();
        scan_lang(lang, text).into_iter().map(|s| (s.name, s.kind, s.line)).collect()
    }

    #[test]
    fn c_goes_through_the_c_scanner_and_text_has_none() {
        assert_eq!(scan_lang(crate::Lang::C, "int f(void) { return 0; }"), scan("int f(void) { return 0; }"));
        assert!(scan_lang(crate::Lang::PLAIN, "def f(): pass").is_empty());
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_definitions() {
        let s = names_in(
            "rust",
            "pub struct Point { x: i32 }\nimpl Point {\n    pub fn new() -> Self { todo!() }\n}\n// fn hidden()\nlet s = \"fn no()\";\nenum E { A }\nmacro_rules! m { () => {} }",
        );
        assert_eq!(
            s,
            vec![
                ("Point".into(), SymKind::Type, 0),
                ("new".into(), SymKind::Function, 2),
                ("E".into(), SymKind::Type, 6),
                ("m".into(), SymKind::Macro, 7),
            ]
        );
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_definitions_after_qualifiers() {
        let s = names_in("rust", "pub const fn new() {}\nstatic mut COUNT: u32 = 0;\nconst unsafe fn raw() {}");
        assert_eq!(
            s,
            vec![
                ("new".into(), SymKind::Function, 0),
                ("COUNT".into(), SymKind::Global, 1),
                ("raw".into(), SymKind::Function, 2),
            ]
        );
    }

    #[cfg(feature = "lang-cpp")]
    #[test]
    fn cpp_scoped_enums() {
        assert_eq!(names_in("cpp", "enum class Color { Red };"), vec![("Color".into(), SymKind::Type, 0)]);
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_definitions_skip_strings() {
        let s =
            names_in("python", "class A:\n    def f(self):\n        \"\"\"def g(): no\"\"\"\n\ndef main():\n    pass");
        assert_eq!(
            s,
            vec![
                ("A".into(), SymKind::Type, 0),
                ("f".into(), SymKind::Function, 1),
                ("main".into(), SymKind::Function, 4)
            ]
        );
    }

    #[cfg(feature = "lang-go")]
    #[test]
    fn go_methods_skip_the_receiver() {
        let s = names_in("go", "func (r *T) Name() string {}\ntype T struct{}\nfunc main() {}");
        assert_eq!(
            s,
            vec![
                ("Name".into(), SymKind::Function, 0),
                ("T".into(), SymKind::Type, 1),
                ("main".into(), SymKind::Function, 2)
            ]
        );
    }

    #[cfg(feature = "lang-shell")]
    #[test]
    fn shell_functions_both_ways() {
        let s = names_in("shellscript", "function a {\n}\nb() {\n}\necho c()");
        assert_eq!(s, vec![("a".into(), SymKind::Function, 0), ("b".into(), SymKind::Function, 2)]);
    }
}
