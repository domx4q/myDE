//! QA round 2: highlighting and symbols of the languages besides C.
#![allow(dead_code)]

use myde_core::lexer::{Lang, LexState, Tok, lex_line};
use myde_core::symbols::scan_lang;
use std::path::Path;

fn lang(file: &str) -> Lang {
    Lang::from_path(Path::new(file))
}

/// Kind of the token at `marker` (first place), read from the top of `text`.
fn tok_at(file: &str, text: &str, marker: &str) -> Option<Tok> {
    let mut state = LexState::Normal;
    for line in text.lines() {
        let (spans, next) = lex_line(lang(file), line, state);
        if let Some(b) = line.find(marker) {
            let at = line[..b].chars().count();
            return spans.iter().find(|s| s.start <= at && at < s.end).map(|s| s.tok);
        }
        state = next;
    }
    panic!("{marker} is not in the text");
}

fn names(file: &str, text: &str) -> Vec<String> {
    scan_lang(lang(file), text).into_iter().map(|s| s.name).collect()
}

/// One odd quote and the rest of the script was shown as a string.
#[cfg(feature = "lang-shell")]
#[test]
fn shell_quotes_do_not_run_on() {
    for (text, want) in [
        ("DIR=$(cd \"$(dirname \"$0\")\" && pwd)\nif x\n", Tok::Keyword),
        ("X=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nif x\n", Tok::Keyword),
        ("awk '\n  { print \"a }\n  if y\n' f\nif x\n", Tok::Keyword),
        ("echo 'C:\\' \"a\"\nif x\n", Tok::Keyword),
        ("echo don\\'t \\\"\nif x\n", Tok::Keyword),
        ("cat <<EOF\ndon't \"do\n  EOF\nEOF\nif x\n", Tok::Keyword),
        ("cat <<-'END' > f\ndon't\n\tEND\nif x\n", Tok::Keyword),
        ("cat <<EOF | tr a b\nit's\nif x\nEOF\n", Tok::String),
        ("grep x <<< \"it's\"\nif x\n", Tok::Keyword),
        ("y=$((1 << 3))\nif x\n", Tok::Keyword),
        ("echo 'a\nif x\n'\n", Tok::String),
        ("n=${n#\"${n%%[!0]*}\"}\nif x\n", Tok::Keyword),
        ("gdb ${f:+-ex \"set x ${f}\"} \\\n  a\nif x\n", Tok::Keyword),
        ("echo \"${x:-don't}\" ${y%'}'}\nif x\n", Tok::Keyword),
        ("printf $'a(\\'b\\')\n' c\nif x\n", Tok::Keyword),
        ("x=$'don\\'t'\nif x\n", Tok::Keyword),
        ("msg=\"$(printf \"Can't open %s\" \"$f\")\"\nif x\n", Tok::Keyword),
        ("((n > 0)) && cat <<EOF\nDon't\nEOF\nif x\n", Tok::Keyword),
        ("y=$((\n 1 << n\n))\nif x\n", Tok::Keyword),
        ("head -n 5 << EOF\nDon't\nEOF\nif x\n", Tok::Keyword),
    ] {
        assert_eq!(tok_at("a.sh", text, "if x"), Some(want), "{text}");
    }
    assert_eq!(tok_at("a.sh", "X=$(dirname \"$0\")\n", "dirname"), Some(Tok::Ident));
}

#[cfg(feature = "lang-js")]
#[test]
fn js_templates_and_regular_expressions_do_not_run_on() {
    for text in [
        "const a = `x \\` y`;\nif (x) {}\n",
        "s.replace(/`/g, '');\nif (x) {}\n",
        "s.match(/^\\/*[/`]$/);\nif (x) {}\n",
        "return /`/.test(s);\nif (x) {}\n",
        "const q = a / b; const r = c / d; // `\nif (x) {}\n",
        "const q = (a + b) / 2 + arr[0] / `4`;\nif (x) {}\n",
    ] {
        assert_eq!(tok_at("a.ts", text, "if (x"), Some(Tok::Keyword), "{text}");
    }
}

#[cfg(feature = "lang-go")]
#[test]
fn go_raw_strings_have_no_escapes() {
    assert_eq!(tok_at("a.go", "var a = `x\\`\nif x {}\n", "if x"), Some(Tok::Keyword));
}

#[cfg(feature = "lang-java")]
#[test]
fn java_text_blocks_and_methods() {
    let text = "String s = \"\"\"\n  it's if y\n  \"\"\";\nif (x) {}\n";
    assert_eq!(tok_at("A.java", text, "if y"), Some(Tok::String));
    assert_eq!(tok_at("A.java", text, "if (x"), Some(Tok::Keyword));
    let src = "import static a.B.c;\npublic class Konto {\n    private int stand = leer(1);\n    public Konto(int s) { stand = s; }\n    \
        @Override\n    public String toString() {\n        return fmt(stand);\n    }\n    \
        static List<String> namen(int[] a) {\n        if (a > b(1)) { rufe(2); }\n        else weiter(3);\n        \
        boolean x = a > b(2);\n        new Konto(3);\n    }\n    int[] feld() { return null; }\n}\ninterface I {\n    void tu(int a);\n}\n";
    assert_eq!(names("A.java", src), ["Konto", "Konto", "toString", "namen", "feld", "I", "tu"]);
}

#[cfg(feature = "lang-data")]
#[test]
fn cmake_functions_and_toml_literals() {
    assert_eq!(names("CMakeLists.txt", "function(baue ziel)\nendfunction()\nmacro( m )\n"), ["baue", "m"]);
    assert_eq!(tok_at("a.toml", "a = 'C:\\' # x\n", "# x"), Some(Tok::Comment));
}

#[cfg(feature = "lang-go")]
#[test]
fn go_function_types_are_no_symbols() {
    let src = "type S struct {\n\tf func(a int) error\n}\nfunc (s *S) Tu(a int) error {\n\tg := func(x int) int { return x }\n}\nfunc Map[T any](x T) {}\n";
    assert_eq!(names("a.go", src), ["S", "Tu", "Map"]);
}

#[cfg(feature = "lang-sql")]
#[test]
fn sql_lists_what_is_created() {
    let src = "DROP TABLE IF EXISTS alt;\nCREATE TABLE app.kunde (id INT);\nALTER TABLE kunde ADD x INT;\n\
        GRANT SELECT ON TABLE kunde TO u;\ncreate or replace view v as select 1;\nEXECUTE FUNCTION f();\n";
    assert_eq!(names("a.sql", src), ["kunde", "v"]);
    assert_eq!(tok_at("a.sql", "select 'C:\\', 1 -- x\n", "-- x"), Some(Tok::Comment));
}

#[cfg(feature = "lang-rust")]
#[test]
fn rust_raw_pointers_are_no_constants() {
    assert_eq!(
        names("a.rs", "struct S {\n    p: *const u8,\n}\npub const fn f() {}\nconst A: i32 = 1;\n"),
        ["S", "f", "A"]
    );
}

#[cfg(feature = "lang-js")]
#[test]
fn ts_imports_are_no_definitions() {
    assert_eq!(
        names("a.ts", "import type Foo from './foo';\nimport { type Bar } from './b';\ntype Eigen = 1;\n"),
        ["Eigen"]
    );
}
