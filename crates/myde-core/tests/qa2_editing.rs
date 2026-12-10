//! QA round 2, editing: typing, Enter, deleting and moving in every language. `|` is the caret.

use myde_core::testutil::{doc_in, run_in, show};
use myde_core::{Selections, Settings, brackets, edit, expand, lines, movement, statement};

/// Types `keys` into file `name`, as the editor does (Enter for `\n`, Backspace for `\u{8}`).
fn typed(name: &str, start: &str, keys: &str) -> String {
    let mut d = doc_in(name, start);
    for c in keys.chars() {
        let st = Settings::default().for_lang(d.lang);
        let e = match c {
            '\n' => edit::enter(&d, &st),
            '\u{8}' => edit::backspace(&d, &st),
            c => edit::type_char(&d, &st, c),
        };
        d.apply(e).unwrap();
    }
    show(&d)
}

/// Code typed from left to right must come out as typed: no closing quote too many or too few.
fn comes_out_as_typed(name: &str, lines: &[&str]) {
    for l in lines {
        assert_eq!(typed(name, "|", l), format!("{l}|"), "{name}");
        // Also as an argument, before a closing bracket that is already there.
        assert_eq!(typed(name, "f(|)", l), format!("f({l}|)"), "{name} in brackets");
    }
}

#[test]
fn escaped_quotes_come_out_as_typed() {
    comes_out_as_typed(
        "t.c",
        &[
            r#"c = '\'';"#,
            r#"c = '"';"#,
            r#"c = '\\';"#,
            r#"puts("\"Hallo\"");"#,
            r#"puts("C:\\");"#,
            r#"printf("a: %d!\n", x);"#,
            r#"c = '"' + "a!";"#,
            r#"// geht's "gut" so"#,
            r#"L'x' + u8"y.""#,
        ],
    );
}

#[test]
fn backspace_takes_the_closing_quote_only_with_its_opening_one() {
    assert_eq!(typed("t.c", "x = \"|\"", "\u{8}"), "x = |");
    assert_eq!(typed("t.c", "x = \"a\\\"|\"", "\u{8}"), "x = \"a\\|\"", "an escaped quote goes alone");
    assert_eq!(typed("t.c", "\"a\"|\"b\"", "\u{8}"), "\"a|\"b\"", "the next string keeps its start");
    assert_eq!(typed("t.c", "f(|)", "\u{8}"), "f|");
}

#[test]
fn enter_looks_at_the_code_not_at_comments_and_strings() {
    assert_eq!(typed("t.c", "while (1) { // endlos|", "\n"), "while (1) { // endlos\n    |");
    assert_eq!(typed("t.c", "    if (x) { /* a */|", "\n"), "    if (x) { /* a */\n        |");
    assert_eq!(typed("t.c", "// so: {|", "\n"), "// so: {\n|");
    assert_eq!(typed("t.c", "puts(\"{|\");", "\n"), "puts(\"{\n|\");");
}

#[test]
fn tabs_stay_tabs() {
    assert_eq!(typed("t.c", "\tif (x) {|}", "\n"), "\tif (x) {\n\t\t|\n\t}");
    let tabs = |s: &str| Settings::default().for_doc(&doc_in("t.c", s)).indent_unit;
    assert_eq!(tabs("int f() {\n\tx;\n    y;\n}"), "\t", "the first indented line decides");
    assert_eq!(tabs("int f() {\n    x;\n\ty;\n}"), "    ");
    assert_eq!(tabs("/*\n * x\n */\n\ty;"), "\t", "one blank is no indentation");
    assert_eq!(tabs(""), "    ");
}

#[test]
fn a_closing_brace_already_in_place_stays_there() {
    // Backspace moved the line left by hand: `}` must not go one step further.
    let start = "int f() {\n    if (x) {\n        y;\n        |\n}";
    assert_eq!(typed("t.c", start, "\u{8}}"), "int f() {\n    if (x) {\n        y;\n    }|\n}");
    assert_eq!(typed("t.c", start, "}"), "int f() {\n    if (x) {\n        y;\n    }|\n}");
}

#[test]
fn word_moves_pass_every_kind_of_blank() {
    // A no-break space (AltGr+Space) used to stop Ctrl+→ and Ctrl+Entf for good.
    for blank in ["\u{a0}", "\u{3000}", "\u{202f}", " \u{a0}\t"] {
        let mut d = doc_in("t.c", &format!("a|{blank}b"));
        d.set_sels(movement::word_right(&d, false));
        assert_eq!(show(&d), format!("a{blank}b|"));
        let mut d = doc_in("t.c", &format!("a{blank}|b"));
        d.set_sels(movement::word_left(&d, false));
        assert_eq!(show(&d), format!("|a{blank}b"));
        assert_eq!(run_in("t.c", &format!("a|{blank}b"), |d| Some(edit::delete_word_right(d))), "a|");
    }
}

#[test]
fn a_character_of_several_code_points_is_one_step() {
    for ch in ["a\u{308}", "e\u{301}\u{323}", "❤\u{fe0f}", "👩\u{200d}💻"] {
        let mut d = doc_in("t.c", &format!("x|{ch}y"));
        d.set_sels(movement::right(&d, false));
        assert_eq!(show(&d), format!("x{ch}|y"));
        d.set_sels(movement::left(&d, false));
        assert_eq!(show(&d), format!("x|{ch}y"));
        assert_eq!(run_in("t.c", &format!("x|{ch}y"), |d| Some(edit::delete(d))), "x|y", "no accent left behind");
    }
    let mut d = doc_in("t.c", "|scho\u{308}n da");
    d.set_sels(movement::word_right(&d, false));
    assert_eq!(show(&d), "scho\u{308}n| da");
    // Invisible characters on their own stay reachable, and no step crosses a line break.
    assert_eq!(run_in("t.c", "|x\u{200b}y", |d| Some(edit::delete(d))), "|\u{200b}y");
    assert_eq!(run_in("t.c", "a|\n\u{301}b", |d| Some(edit::delete(d))), "a|\u{301}b");
}

#[test]
fn complete_statement_after_a_condition_with_its_statement() {
    let c = |s: &str| run_in("t.c", s, |d| Some(statement::complete_statement(d, &Settings::default())));
    assert_eq!(c("void f() {\n    if (x) g()|\n}"), "void f() {\n    if (x) g();\n    |\n}");
    assert_eq!(c("    if (x) g(h(1|"), "    if (x) g(h(1));\n    |");
    assert_eq!(c("    for (;;) g()|"), "    for (;;) g();\n    |");
    assert_eq!(c("    if ((a) && (b)|"), "    if ((a) && (b)) {\n        |\n    }");
    assert_eq!(c("    if (f(x))|"), "    if (f(x)) {\n        |\n    }");
}

#[test]
fn several_copied_lines_go_back_to_as_many_carets() {
    let mut d = doc_in("t.c", "  a|b\nx|y");
    let (text, whole) = edit::copy_text(&d);
    d.apply(edit::paste(&d, &text, whole)).unwrap();
    assert_eq!(show(&d), "  ab\n  a|b\nxy\nx|y", "each caret its own line");
    assert_eq!(run_in("t.c", "a|\nb|", |d| Some(edit::paste(d, "x\n", true))), "x\na|\nx\nb|");
}

#[test]
fn block_comment_at_a_caret_inside_one_removes_it() {
    let c = |s: &str| run_in("t.c", s, lines::comment_block);
    assert_eq!(c("a /* b| c */ d"), "a  b| c  d", "not a comment in a comment, which ends too early");
    assert_eq!(c("a|"), "a/*|*/");
    assert_eq!(c("a/*|*/"), "a|");
    assert_eq!(c("/* x\n y|\n*/ z"), " x\n y|\n z");
    assert_eq!(c("/* a */ |b /* c */"), "/* a */ /*|*/b /* c */", "between two comments");
    assert_eq!(c("s = \"/*\"; |x; /* c */"), "s = \"/*\"; /*|*/x; /* c */", "opened in a string");
}

#[test]
fn extend_selection_stops_at_the_string() {
    let steps = |name: &str, s: &str| {
        let mut d = doc_in(name, s);
        let list = brackets::scan(d.rope(), d.lang);
        let mut out = Vec::new();
        for _ in 0..4 {
            let sel = expand::expand(&d, &list, &[], d.sels().primary());
            d.set_sels(Selections::new(vec![sel], 0));
            out.push(d.rope().slice(sel.from()..sel.to()).to_string());
        }
        out
    };
    assert_eq!(steps("t.c", "x = f(\"a b|c\", 2);"), ["bc", "a bc", "\"a bc\"", "\"a bc\", 2"]);
    assert_eq!(steps("t.c", "x = f(\"a \\\"b|c\", 2);"), ["bc", "a \\\"bc", "\"a \\\"bc\"", "\"a \\\"bc\", 2"]);
    assert_eq!(steps("t.c", "f(\"a\", b|c, \"d\");")[..2], ["bc", "\"a\", bc, \"d\""], "not between two strings");
}

#[cfg(feature = "lang-python")]
mod python {
    use super::*;

    #[test]
    fn strings_come_out_as_typed() {
        comes_out_as_typed(
            "t.py",
            &[
                r#"print(f"Wert: {x}")"#,
                "x = f'{a}' + rb'.' + \"it's\"",
                r#"d["a."] = 'b!'"#,
                r#""""Doku.""""#,
                "'''Doku.'''",
                r#"x = """#,
            ],
        );
    }

    #[test]
    fn three_quotes_bring_their_end() {
        assert_eq!(typed("t.py", "    |", "\"\"\""), "    \"\"\"|\"\"\"");
        assert_eq!(typed("t.py", "|", "\"\"\"\na\n\"\"\""), "\"\"\"\na\n\"\"\"|");
        assert_eq!(typed("t.py", "\"\"\"\na\n|", "\"\"\""), "\"\"\"\na\n\"\"\"|", "an open one ends");
        assert_eq!(typed("t.py", "|", "\"\"\"\u{8}"), "\"\"|", "Backspace takes the end back");
        assert_eq!(typed("t.py", "|", "\"\"\"\u{8}\u{8}\u{8}"), "|");
    }

    #[test]
    fn enter_after_a_colon() {
        assert_eq!(typed("t.py", "if x:  # warum|", "\n"), "if x:  # warum\n    |");
        assert_eq!(typed("t.py", "# Hinweis:|", "\n"), "# Hinweis:\n|");
        assert_eq!(typed("t.py", "\tif x:|", "\n"), "\tif x:\n\t\t|", "never tabs and spaces");
        assert_eq!(typed("t.py", "print(|)", "\n"), "print(\n    |\n)");
    }

    #[test]
    fn complete_statement_leaves_one_line_blocks_alone() {
        let py = |s: &str| run_in("t.py", s, |d| Some(statement::complete_statement(d, &Settings::default())));
        assert_eq!(py("if x: return|"), "if x: return\n|");
        assert_eq!(py("class A: pass|"), "class A: pass\n|");
        assert_eq!(py("if x[1:2]|"), "if x[1:2]:\n    |");
        assert_eq!(py("while n := f()|"), "while n := f():\n    |");
        assert_eq!(py("async def f()|"), "async def f():\n    |");
    }
}

#[cfg(feature = "lang-shell")]
#[test]
fn shell_quotes_and_blocks() {
    comes_out_as_typed("t.sh", &[r"echo 'it'\''s'", r"x='C:\'; y='a'", r#"[ "$a" = "b." ]; echo "\"$a\"""#]);
    assert_eq!(typed("t.sh", "|", r#"echo "$(ls "$x")""#), r#"echo "$(ls "$x")"|"#);
    for (head, inner) in [
        ("if [ -f x ]; then", "    "),
        ("    for i in 1 2; do  # alle", "        "),
        ("else", "    "),
        ("case $x in", "    "),
        ("f() {", "    "),
        ("for i in", ""),
        ("# so: then", ""),
        ("echo \"else\"", ""),
        ("fi", ""),
    ] {
        assert_eq!(typed("t.sh", &format!("{head}|"), "\n"), format!("{head}\n{inner}|"));
    }
}

#[cfg(feature = "lang-sql")]
#[test]
fn sql_quotes_and_column_lists() {
    comes_out_as_typed("t.sql", &["SELECT 'it''s' FROM \"T\" WHERE x = 'a%';", r"x LIKE 'C:\' AND y = 'b.'"]);
    assert_eq!(typed("t.sql", "CREATE TABLE t (|);", "\n"), "CREATE TABLE t (\n    |\n);");
}

#[cfg(feature = "lang-rust")]
#[test]
fn rust_lifetimes_characters_and_blocks() {
    comes_out_as_typed(
        "t.rs",
        &[r#"let c = '\''; let d = '"'; let s = "x!"; b"a.""#, "fn f<'a>(x: &'a str, y: \"b.\")"],
    );
    let rs = |s: &str| run_in("t.rs", s, |d| Some(statement::complete_statement(d, &Settings::default())));
    for head in ["impl Foo", "pub trait Form", "    match x", "    loop", "pub enum E"] {
        let indent = &head[..head.len() - head.trim_start().len()];
        assert_eq!(rs(&format!("{head}|")), format!("{head} {{\n{indent}    |\n{indent}}}"));
    }
    assert_eq!(rs("    let x = match_it(y)|"), "    let x = match_it(y);\n    |");
}

#[cfg(feature = "lang-go")]
#[test]
fn go_import_lists_open_with_tabs() {
    assert_eq!(typed("t.go", "import (|)", "\n"), "import (\n\t|\n)");
    let go = |s: &str| run_in("t.go", s, |d| Some(statement::complete_statement(d, &Settings::default())));
    assert_eq!(go("type Punkt struct|"), "type Punkt struct {\n\t|\n}");
}

#[cfg(feature = "lang-java")]
#[test]
fn java_heads_get_a_block_not_a_semicolon() {
    let java = |s: &str| run_in("T.java", s, |d| Some(statement::complete_statement(d, &Settings::default())));
    assert_eq!(java("public class Foo|"), "public class Foo {\n    |\n}");
    assert_eq!(java("class A {\n    void f()|\n}"), "class A {\n    void f() {\n        |\n    }\n}");
    assert_eq!(java("class A {\n    int x = f()|\n}"), "class A {\n    int x = f();\n    |\n}");
    assert_eq!(java("class A {\n    @Override|\n}"), "class A {\n    @Override\n    |\n}");
    let body = |s: &str| format!("class A {{\n    void f() {{\n{s}\n    }}\n}}");
    assert_eq!(java(&body("        try|")), body("        try {\n            |\n        }"));
    assert_eq!(java(&body("        } catch (E e|")), body("        } catch (E e) {\n            |\n        }"));
    assert_eq!(java(&body("        g()|")), body("        g();\n        |"));
}

#[cfg(feature = "lang-js")]
#[test]
fn js_and_ts_strings_and_heads() {
    comes_out_as_typed("t.js", &["s = `a ${b(1)} 'x.'`;", r#"f('a', "b.", {x: ["c."]});"#, r"f('it\'s')"]);
    let ts = |s: &str| run_in("t.ts", s, |d| Some(statement::complete_statement(d, &Settings::default())));
    assert_eq!(ts("export interface Form|"), "export interface Form {\n    |\n}");
    assert_eq!(ts("try|"), "try {\n    |\n}");
}

#[cfg(feature = "lang-cpp")]
#[test]
fn cpp_namespaces_and_classes() {
    let cpp = |s: &str| run_in("t.cpp", s, |d| Some(statement::complete_statement(d, &Settings::default())));
    assert_eq!(cpp("namespace a|"), "namespace a {\n    |\n}");
    assert_eq!(cpp("using namespace std|"), "using namespace std;\n|");
    assert_eq!(cpp("class A|"), "class A {\n    |\n};");
}

#[test]
fn vim_paragraph_moves_from_the_line_after_the_last_break() {
    use myde_core::vim::{Motion, target};
    let rope = myde_core::Rope::from_str("a\n");
    for op in [false, true] {
        assert_eq!(target(&rope, 2, Motion::ParaFwd, None, op), Some(2), "nothing further down");
        assert_eq!(target(&rope, 2, Motion::ParaFwd, Some(2), op), None);
        assert_eq!(target(&rope, 2, Motion::ParaBack, None, op), Some(0));
    }
}
