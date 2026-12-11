//! QA round 7 (mutation testing of the parsers that see untrusted input): lexer, Markdown view.

use myde_core::lang::Lang;
use myde_core::lexer::{LexState, Tok, lex_line};

#[allow(dead_code)]
fn lang(id: &str) -> Lang {
    myde_core::lang::all().into_iter().find(|l| l.id == id).unwrap()
}

#[cfg(feature = "lang-shell")]
fn shell() -> Lang {
    lang("shellscript")
}

/// The texts of the string tokens of `line` and the state after it.
#[allow(dead_code)]
fn strings(lang: Lang, line: &str, state: LexState) -> (Vec<String>, LexState) {
    let chars: Vec<char> = line.chars().collect();
    let (spans, next) = lex_line(lang, line, state);
    let texts = spans.iter().filter(|s| s.tok == Tok::String).map(|s| chars[s.start..s.end].iter().collect()).collect();
    (texts, next)
}

/// Every `<<` counted the `((` before it from the line start again: a shell line full of
/// here-document starts took seconds per lexing (and the editor lexes visible lines per frame).
#[cfg(feature = "lang-shell")]
#[test]
fn many_heredoc_starts_on_one_line_stay_linear() {
    for pat in ["<<a ", "<<-a ", "((<<a "] {
        let line = pat.repeat(30_000 / pat.len());
        let t = std::time::Instant::now();
        let (spans, state) = lex_line(shell(), &line, LexState::Normal);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{pat:?}: {:?}", t.elapsed());
        assert!(!spans.is_empty());
        // Inside an open `((` there is no here-document, else the last one wins.
        assert_eq!(matches!(state, LexState::Str(_)), !pat.starts_with("(("), "{pat:?}: {state:?}");
    }
}

/// The `((` count stays exact when it is counted on from call to call: a shift inside `((…))`
/// is none, a `<<` after the closing `))` is one again, as is one after an unclosed `((`'s pair.
#[cfg(feature = "lang-shell")]
#[test]
fn heredoc_needs_closed_double_parens_before_it() {
    let sh = shell();
    let doc = |line: &str| matches!(lex_line(sh, line, LexState::Normal).1, LexState::Str(_));
    assert!(doc("cat <<EOF"));
    assert!(!doc("echo $(( 1 <<EOF"));
    assert!(doc("x=$(( 1 << 2 )); cat <<EOF"));
    assert!(!doc("x=$(( 1 << 2 )); y=$(( 3 <<EOF"));
    assert!(doc("a=$(( (1) )) <<x; b=$(( 2 )) cat <<EOF"));
    assert!(!doc("3 <<EOF"), "a line starting with a number is arithmetic");
}

/// C: a `\` at the end of a line carries a string on only while the string is still open; an
/// escaped quote does not close it.
#[test]
fn c_strings_go_on_after_a_backslash_only_while_open() {
    let c = Lang::C;
    assert_eq!(strings(c, r#"s = "a\"b \"#, LexState::Normal).1, LexState::Str(myde_core::lexer::StrEnd::Double));
    assert_eq!(strings(c, r#"x = "a"; y \"#, LexState::Normal).1, LexState::Normal);
    assert_eq!(strings(c, r#"x = "a\\" \"#, LexState::Normal).1, LexState::Normal, "an escaped backslash");
}

/// Shell strings: an escaped quote stays inside, quotes inside `$(…)` are its own, a `'` in
/// `"${x:-don't}"` is an ordinary char, a backtick does not end `$'…'`.
#[cfg(feature = "lang-shell")]
#[test]
fn shell_strings_end_at_their_own_quote() {
    let sh = shell();
    let s = |line: &str| strings(sh, line, LexState::Normal).0;
    assert_eq!(s(r#"echo "a\"b" c"#), [r#""a\"b""#]);
    assert_eq!(s(r#"echo "$(echo '"')" x"#), [r#""$(echo '"')""#]);
    assert_eq!(s(r#"echo "${x:-don't}" y"#), [r#""${x:-don't}""#]);
    assert_eq!(s("echo $'a`b' x"), ["$'a`b'"]);
}

/// A here-document ends only at its own word, not at a line that merely resembles it.
#[cfg(feature = "lang-shell")]
#[test]
fn a_heredoc_ends_only_at_its_word() {
    let sh = shell();
    let (_, open) = strings(sh, "cat <<EOF", LexState::Normal);
    assert!(matches!(open, LexState::Str(_)));
    for line in ["EOG", "FOE", "EOE", "XYZ", "eof", "EO", "EOFF", "AOF", "GOG", "", "EOF "] {
        assert_eq!(strings(sh, line, open).1, open, "{line:?} must not end it");
    }
    assert_eq!(strings(sh, "EOF", open).1, LexState::Normal);
    let (_, tabs) = strings(sh, "cat <<-END", LexState::Normal);
    assert_eq!(strings(sh, "\t\tEND", tabs).1, LexState::Normal);
}

/// Python: a triple-quoted string ends at three quotes, not at two.
#[cfg(feature = "lang-python")]
#[test]
fn triple_quotes_end_at_three_quotes() {
    let (s, next) = strings(lang("python"), r#"x = """ab"" c""" + y"#, LexState::Normal);
    assert_eq!(s, [r#""""ab"" c""""#]);
    assert_eq!(next, LexState::Normal);
}

/// JavaScript: a regular expression ends at its unescaped closing `/` (included); `/>` at the line
/// start closes a JSX tag and starts no regular expression.
#[cfg(feature = "lang-js")]
#[test]
fn js_regex_literals_and_jsx_ends() {
    let js = lang("javascript");
    assert_eq!(strings(js, r"x = /a\/b/g;", LexState::Normal).0, [r"/a\/b/"]);
    assert_eq!(strings(js, "x = (/[/]x/);", LexState::Normal).0, ["/[/]x/"]);
    assert!(strings(js, "/> <br/>", LexState::Normal).0.is_empty());
}

/// The texts of the tokens of kind `tok` in `line`.
#[allow(dead_code)]
fn toks(lang: Lang, line: &str, tok: Tok) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let spans = lex_line(lang, line, LexState::Normal).0;
    spans.iter().filter(|s| s.tok == tok).map(|s| chars[s.start..s.end].iter().collect()).collect()
}

/// An attribute ends at the `]` that closes its `[`, nested brackets included; the code after
/// it is code again.
#[cfg(feature = "lang-rust")]
#[test]
fn rust_attributes_end_at_their_own_bracket() {
    let rs = lang("rust");
    assert_eq!(toks(rs, "#![a[0]] #[b] fn f() {}", Tok::Preproc), ["#![a[0]]", "#[b]"]);
    assert_eq!(toks(rs, "#[doc(a[1])] fn f() {}", Tok::Preproc), ["#[doc(a[1])]"]);
    assert_eq!(toks(rs, "#[doc(a[1])] fn f() {}", Tok::Keyword), ["fn"]);
}

/// A TOML table header ends at its closing brackets; a comment after it stays a comment.
#[cfg(feature = "lang-data")]
#[test]
fn toml_headers_end_at_their_bracket() {
    let toml = lang("toml");
    let line = "[[bin]] # zwei";
    let spans = lex_line(toml, line, LexState::Normal).0;
    let chars: Vec<char> = line.chars().collect();
    let texts: Vec<String> = spans.iter().map(|s| chars[s.start..s.end].iter().collect()).collect();
    assert_eq!(texts.first().map(String::as_str), Some("[[bin]]"), "{texts:?}");
    assert_eq!(toks(toml, line, Tok::Comment), ["# zwei"]);
}

/// C: a string carried over from the line before ends with this line unless a `\` carries it on
/// again.
#[test]
fn a_carried_c_string_stops_without_a_new_backslash() {
    let open = LexState::Str(myde_core::lexer::StrEnd::Double);
    assert_eq!(strings(Lang::C, "abc", open).1, LexState::Normal);
    assert_eq!(strings(Lang::C, "abc \\", open).1, open);
    assert_eq!(strings(Lang::C, "abc\" x", open), (vec!["abc\"".to_string()], LexState::Normal));
}

/// Only `#[…]` and `#![…]` are attributes, not any `#` before a bracket.
#[cfg(feature = "lang-rust")]
#[test]
fn only_hash_bracket_starts_an_attribute() {
    let rs = lang("rust");
    assert!(toks(rs, "x #y[0] #!z", Tok::Preproc).is_empty());
}

/// Annotations start with a letter or `_`.
#[cfg(feature = "lang-java")]
#[test]
fn annotations_start_with_a_letter_or_underscore() {
    let java = lang("java");
    assert_eq!(toks(java, "@_Ann @Over.ride @1 class X {}", Tok::Preproc), ["@_Ann", "@Over.ride"]);
}

/// Variables: `${…}` ends at its brace (a quote inside is a char outside shell), special variables
/// are two chars, `$` before anything else is just a `$`.
#[cfg(all(feature = "lang-shell", feature = "lang-data"))]
#[test]
fn dollar_variables_end_where_they_should() {
    let make = myde_core::lang::all().into_iter().find(|l| l.id == "makefile").unwrap();
    let vars = |lang: Lang, line: &str| -> Vec<String> {
        toks(lang, line, Tok::Type).into_iter().filter(|t| t.starts_with('$')).collect()
    };
    assert_eq!(vars(make, "X = ${A'} y"), ["${A'}"]);
    assert_eq!(vars(make, "X = ${HOME}/x"), ["${HOME}"]);
    let sh = shell();
    assert_eq!(toks(sh, "echo ${x'} y", Tok::Type), ["${x'}"]);
    assert_eq!(toks(sh, "echo $? $. $#", Tok::Type), ["$?", "$#"]);
}

/// Numbers keep their exponent sign, digit separators, dots and suffixes; a minus after a plain
/// digit is an operator.
#[test]
fn numbers_take_exponents_and_suffixes() {
    assert_eq!(
        toks(Lang::C, "x = 1e+5 + 1.5E-2 + 0x1p-3 + 2-1 + 1_000.5f;", Tok::Number),
        ["1e+5", "1.5E-2", "0x1p-3", "2", "1", "1_000.5f"]
    );
}

/// A name followed by `(` (blanks between allowed) is a function call.
#[test]
fn a_call_may_have_blanks_before_its_parenthesis() {
    assert_eq!(toks(Lang::C, "foo (1); bar;", Tok::Function), ["foo"]);
}

/// Here-documents exist only in shell: `<<` in C is a shift and never opens a string.
#[test]
fn c_shifts_open_no_heredoc() {
    assert_eq!(lex_line(Lang::C, "int y = a <<b;", LexState::Normal).1, LexState::Normal);
    assert_eq!(strings(Lang::C, "r\"x\"", LexState::Normal).0, ["\"x\""], "no raw strings in C");
}

/// Rust: raw strings with and without `b` and hashes end at their own quote and hash count;
/// `x!=` is a comparison, `name!` a macro; a lifetime may end the line; a lone `'` is a mark.
#[cfg(feature = "lang-rust")]
#[test]
fn rust_raw_strings_macros_lifetimes() {
    let rs = lang("rust");
    let s = |line: &str| strings(rs, line, LexState::Normal);
    assert_eq!(s(r#"a = br"x\" + r"y";"#).0, [r#"br"x\""#, r#"r"y""#]);
    assert_eq!(s(r###"a = r##"q"#b"## + 1;"###), (vec![r###"r##"q"#b"##"###.to_string()], LexState::Normal));
    assert_eq!(toks(rs, "if x!= y { println!(\"\") }", Tok::Function), ["println!"]);
    assert_eq!(toks(rs, "impl<'a", Tok::Type), ["'a"]);
    assert!(toks(rs, "a ' b", Tok::Punct).contains(&"'".to_string()));
}

/// Python: `"a"` is a plain string, not the start of a triple-quoted one.
#[cfg(feature = "lang-python")]
#[test]
fn a_plain_python_string_is_not_triple() {
    assert_eq!(
        strings(lang("python"), r#"x = "a" + y"#, LexState::Normal),
        (vec![r#""a""#.to_string()], LexState::Normal)
    );
}

/// TOML: a literal string ends at the next `'` (no escapes).
#[cfg(feature = "lang-data")]
#[test]
fn toml_literal_strings_end_at_the_next_quote() {
    assert_eq!(strings(lang("toml"), r"k = 'a\' # c", LexState::Normal).0, [r"'a\'"]);
}

/// All tokens of `line` with their texts.
#[allow(dead_code)]
fn all(lang: Lang, line: &str) -> Vec<(String, Tok)> {
    let chars: Vec<char> = line.chars().collect();
    lex_line(lang, line, LexState::Normal).0.iter().map(|s| (chars[s.start..s.end].iter().collect(), s.tok)).collect()
}

/// Markdown in the editor: quotes are comments, list markers and numbers with a dot are marks,
/// inline code runs from backtick to backtick.
#[cfg(feature = "lang-data")]
#[test]
fn markdown_lines_in_the_editor() {
    let md = lang("markdown");
    assert_eq!(all(md, "> zitat `x`"), [("> zitat `x`".to_string(), Tok::Comment)]);
    assert_eq!(toks(md, "- a `b` c", Tok::Punct), ["-"]);
    assert_eq!(toks(md, "- a `b` c", Tok::String), ["`b`"]);
    assert!(toks(md, "-a `b`", Tok::Punct).is_empty());
    assert_eq!(toks(md, "12. x `c`", Tok::Punct), ["12."]);
    assert_eq!(toks(md, "12. x `c`", Tok::String), ["`c`"]);
    assert!(toks(md, "12 x", Tok::Punct).is_empty());
    assert_eq!(toks(md, "`a` und `b` `c", Tok::String), ["`a`", "`b`"]);
    let spans = lex_line(md, "1. `c`", LexState::Normal).0;
    assert!(spans.windows(2).all(|w| w[0].end <= w[1].start), "{spans:?}");
}

/// YAML: document markers, list dashes and `key:` only with a blank (or the end) after the colon;
/// TOML has no document markers.
#[cfg(feature = "lang-data")]
#[test]
fn yaml_markers_dashes_and_keys() {
    let yaml = lang("yaml");
    assert_eq!(toks(yaml, "--- x", Tok::Preproc), ["--- x"]);
    assert_eq!(toks(yaml, "...", Tok::Preproc), ["..."]);
    assert!(toks(lang("toml"), "--- = 1", Tok::Preproc).is_empty());
    assert_eq!(toks(yaml, "- a: 1", Tok::Punct).first().map(String::as_str), Some("-"));
    assert_eq!(toks(yaml, "- a: 1", Tok::Function), ["a"]);
    assert!(toks(yaml, "a:b", Tok::Function).is_empty());
}

/// Makefile: targets and variables (`?=`/`+=` not part of the name), keywords and recipe lines
/// are neither.
#[cfg(feature = "lang-data")]
#[test]
fn makefile_targets_variables_recipes() {
    let make = myde_core::lang::all().into_iter().find(|l| l.id == "makefile").unwrap();
    assert_eq!(toks(make, "all: main.o", Tok::Function), ["all"]);
    assert!(toks(make, "all: main.o", Tok::Type).is_empty());
    let cc = toks(make, "CC ?= gcc", Tok::Type);
    assert!(cc.len() == 1 && cc[0].trim() == "CC", "{cc:?}");
    assert!(toks(make, "\techo a: b", Tok::Function).is_empty(), "a recipe line");
    assert!(toks(make, "foo $(x)", Tok::Function).is_empty());
    assert!(toks(make, "export CC = gcc", Tok::Type).iter().all(|t| !t.contains("export")));
}

mod markdown_view {
    use myde_core::markdown::render;

    fn texts(src: &str) -> Vec<String> {
        render(src, 200).texts()
    }

    /// Loose lists (blank lines between items) keep a blank line between their items, also inside
    /// quotes; tight lists none, and never one before the first item.
    #[test]
    fn loose_and_tight_lists() {
        assert_eq!(texts("- a\n- b\n"), ["• a", "• b"]);
        assert_eq!(texts("- a\n\n- b\n"), ["• a", "", "• b"]);
        assert_eq!(texts("> > - a\n> >\n> > - b\n"), ["│ │ • a", "│ │", "│ │ • b"]);
    }

    /// An HTML block stands apart from the paragraph before it, without a trailing empty line.
    #[test]
    fn html_blocks_are_blocks_of_their_own() {
        assert_eq!(texts("a\n\n<div>b</div>\n"), ["a", "", "<div>b</div>"]);
        assert_eq!(texts("<p>x</p>\n\nnext\n"), ["<p>x</p>", "", "next"]);
    }

    /// Table cells land in their own columns, row by row.
    #[test]
    fn table_cells_and_rows() {
        assert_eq!(texts("|a|b|\n|-|-|\n|1|2|\n|3|4|\n"), ["a │ b", "──┼──", "1 │ 2", "3 │ 4"]);
    }

    /// Emphasis, strong and strikethrough end where their markers end.
    #[test]
    fn inline_styles_end_with_their_markers() {
        let r = render("*a* b **c** d ~~e~~ f", 200);
        let looks: Vec<(String, bool, bool, bool)> =
            r.lines[0].spans.iter().map(|(t, l)| (t.clone(), l.italic, l.bold, l.strike)).collect();
        let want = [("a", true, false, false), ("c", false, true, false), ("e", false, false, true)];
        for (text, i, b, s) in want {
            assert!(looks.iter().any(|l| l.0.trim() == text && (l.1, l.2, l.3) == (i, b, s)), "{text}: {looks:?}");
        }
        for plain in ["b", "d", "f"] {
            assert!(looks.iter().any(|l| l.0.trim() == plain && !l.1 && !l.2 && !l.3), "{plain}: {looks:?}");
        }
    }

    /// A line break in the source is a blank; two blanks before it make a real break.
    #[test]
    fn soft_and_hard_breaks() {
        assert_eq!(texts("a\nb"), ["a b"]);
        assert_eq!(texts("a  \nb"), ["a", "b"]);
    }

    /// Quotes nest up to 32 levels; deeper ones stay at that level, and the text after them is
    /// back at the top.
    #[test]
    fn deep_nesting_is_capped_and_closes_again() {
        let t = texts(&format!("{}x\n\nnach\n", "> ".repeat(40)));
        assert_eq!(t[0], format!("{}x", "│ ".repeat(32)));
        assert_eq!(t.last().map(String::as_str), Some("nach"));
        let t = texts(&format!("{}x\n", "> ".repeat(32)));
        assert_eq!(t[0], format!("{}x", "│ ".repeat(32)));
    }

    /// A table gets columns exactly from the width its narrowest cells and separators need, and
    /// no line is wider than the view; below that each row is one wrapped line.
    #[test]
    fn tables_switch_to_columns_exactly_when_they_fit() {
        let src = "|ab|c|\n|-|-|\n|d|e|\n";
        let r = render(src, 5);
        assert_eq!(r.texts(), ["a │ c", "b │", "──┼──", "d │ e"]);
        assert_eq!(r.copy(0, 99), "a │ c\nb │\n\nd │ e", "the rule copies as an empty line");
        let r = render(src, 4);
        assert_eq!(r.texts(), ["ab │", "c", "d │", "e"]);
        assert_eq!(r.copy(0, 99), "ab │ c\nd │ e");
    }

    /// Shrinking columns: proportional to their text, never below their longest word, the room
    /// left over going to the last column.
    #[test]
    fn table_columns_shrink_fairly() {
        let fits = |src: &str, w: usize| {
            let t = render(src, w).texts();
            assert!(t.iter().all(|l| l.chars().count() <= w), "{w}: {t:?}");
            t
        };
        let t = fits("|abcdefghij|x y z w v u t s|\n|-|-|\n", 19);
        assert_eq!(t[0], "abcdefghij │ x y z", "the long word stays whole");
        let t = fits("|aaaaaaaaaaaaaaaaaaaa|bbbb|\n|-|-|\n", 20);
        assert_eq!(t[..2], ["aaaaaaaaaaaaaa │ bbb", "aaaaaa         │ b"]);
        let t = fits("|abc|def|ghi|\n|-|-|-|\n", 14);
        assert_eq!(t, ["ab │ de │ ghi", "c  │ f  │", "───┼────┼─────"]);
    }

    /// In a narrow view list markers stay as long as the item keeps two columns, quote bars from
    /// four columns on (dimmed), and a wrapped code line continues after a dimmed arrow.
    #[test]
    fn narrow_markers_bars_and_arrows() {
        assert_eq!(texts_w("- ab", 4), ["• ab"]);
        assert_eq!(texts_w("10. ab", 6), ["10. ab"]);
        let r = render("> ab", 4);
        assert_eq!(r.texts(), ["│ ab"]);
        assert!(r.lines[0].spans.iter().all(|(_, l)| l.dim));
        let r = render("```\nabcdefghijkl\n```", 8);
        assert_eq!(r.texts(), [" abcdefg", " ↪hijkl"]);
        assert!(r.lines[1].spans.iter().any(|(t, l)| t == "↪" && l.dim));
    }

    fn texts_w(src: &str, w: usize) -> Vec<String> {
        render(src, w).texts()
    }
}

/// Python triple quotes: a lone quote pair inside does not end the string, three equal letters
/// start none.
#[cfg(feature = "lang-python")]
#[test]
fn python_triple_quotes_need_three_quotes() {
    let py = lang("python");
    assert_eq!(strings(py, r#"x = """a"b"c""" + y"#, LexState::Normal).0, [r#""""a"b"c""""#]);
    assert!(toks(py, "aaa = 1", Tok::String).is_empty());
}

/// Shell: a `'` inside `${…}` within double quotes is no quote; `$'…'` strings anywhere.
#[cfg(feature = "lang-shell")]
#[test]
fn shell_quotes_inside_parameters_and_ansi_strings() {
    let sh = shell();
    assert_eq!(strings(sh, r#"echo "${x'}" ok"#, LexState::Normal).0, [r#""${x'}""#]);
    assert_eq!(strings(sh, r#"echo "$(echo "${x'}")" ok"#, LexState::Normal).0, [r#""$(echo "${x'}")""#]);
    assert_eq!(strings(sh, r#"y=${a:-"${x'}"} ok"#, LexState::Normal), (vec![], LexState::Normal));
    assert_eq!(strings(sh, "echo $'a b' c", LexState::Normal).0, ["$'a b'"]);
    assert_eq!(strings(sh, "x=1; echo $'a' b c d e", LexState::Normal).0, ["$'a'"]);
}

/// An indented inner attribute ends at its own bracket.
#[cfg(feature = "lang-rust")]
#[test]
fn indented_inner_attribute() {
    assert_eq!(toks(lang("rust"), "   #![a[0]] x", Tok::Preproc), ["#![a[0]]"]);
}

/// Markdown in the editor: a line starting with a dot is no numbered item.
#[cfg(feature = "lang-data")]
#[test]
fn markdown_dot_without_number() {
    assert!(toks(lang("markdown"), ".hidden file", Tok::Punct).is_empty());
    assert_eq!(toks(lang("markdown"), "12. item", Tok::Punct), ["12."]);
}

/// Extract Function: which loop stands around the selected lines (a `break` or a variable read in
/// the next round depends on it).
mod extract_loops {
    use myde_core::extract::region;
    use myde_core::lexer::Lang;
    use ropey::Rope;

    fn loop_of(text: &str, line: usize) -> Option<&str> {
        let r = region(&Rope::from_str(text), Lang::C, line, line).unwrap();
        r.loop_start.map(|p| text[p..].split(|c: char| !c.is_alphanumeric()).next().unwrap())
    }

    /// Braceless heads: an `if` inside a `for`, the body of a `do`.
    #[test]
    fn braceless_loops() {
        assert_eq!(loop_of("void f(int n) {\n    for (;;)\n        if (n)\n            n--;\n}\n", 3), Some("for"));
        assert_eq!(loop_of("void f(int n) {\n    do\n        n--;\n    while (n);\n}\n", 2), Some("do"));
        let plain_block = "void f(int n) {\n    while (n) {\n        {\n            n--;\n        }\n    }\n}\n";
        assert_eq!(loop_of(plain_block, 3), Some("while"), "past a plain block");
    }

    /// An `else` belongs to the nearest free `if` at its level: inner `if`/`else` pairs and `if`s
    /// inside braces are skipped.
    #[test]
    fn an_else_finds_its_own_if() {
        let inner_pair = "void f(int a, int b, int n) {\n    while (n)\n        if (a)\n            if (b)\n                n--;\n            else\n                n -= 2;\n        else\n            n++;\n}\n";
        assert_eq!(loop_of(inner_pair, 8), Some("while"));
        let loop_between = "void f(int a, int n) {\n    if (a)\n        while (n)\n            if (n > 1)\n                n--;\n            else\n                n -= 2;\n    else\n        n++;\n}\n";
        assert_eq!(loop_of(loop_between, 8), None, "the while belongs to the then branch only");
        let braced = "void f(int a, int b, int n) {\n    while (n)\n        if (a) {\n            if (b) n--;\n        } else\n            n++;\n}\n";
        assert_eq!(loop_of(braced, 5), Some("while"));
        // An `else` without any `if` (no valid C, but typed half-way) stops the search quietly.
        let stray = "void f(int n) {\n    while (n) {\n        else\n            n--;\n    }\n}\n";
        assert_eq!(loop_of(stray, 3), None);
    }
}

/// Extract Function: which selections are refused and why.
mod extract_region {
    use myde_core::extract::{ExtractError, region};
    use myde_core::lexer::Lang;
    use ropey::Rope;

    fn reg(text: &str, first: usize, last: usize) -> Result<(usize, Option<usize>), ExtractError> {
        region(&Rope::from_str(text), Lang::C, first, last).map(|r| (r.fn_open, r.loop_start))
    }

    /// A label opening the function body is a label like any other: a `goto` outside may not
    /// jump into the lines, and a `goto` back after the lines makes a loop around them.
    #[test]
    fn a_label_at_the_start_of_the_body_counts() {
        let first = "void f(int n) {\nagain:\n    n--;\n    if (n) goto again;\n}\n";
        assert_eq!(reg(first, 1, 2), Err(ExtractError::Label));
        assert_eq!(reg(first, 2, 2), Ok((14, Some(16))));
        let second = "void f(int n) {\n    g();\nagain:\n    n--;\n    if (n) goto again;\n}\n";
        assert_eq!(reg(second, 2, 3), Err(ExtractError::Label));
        assert_eq!(reg(second, 3, 3), Ok((14, Some(25))));
        let forward = "void f(int n) {\n    n++;\nend:\n    n--;\n    goto end;\n}\n";
        assert_eq!(reg(forward, 1, 1), Ok((14, None)), "a label after the lines is no loop");
    }

    /// The definition starts at its type, a comment above it included, also with the name and
    /// `(` apart.
    #[test]
    fn where_the_definition_starts() {
        let start = |t: &str| {
            let line = t.lines().position(|l| l.contains("n++")).unwrap();
            region(&Rope::from_str(t), Lang::C, line, line).unwrap().fn_start
        };
        assert_eq!(start("int x;\n\nvoid f (int n) {\n    n++;\n}\n"), 8);
        assert_eq!(start("int x;\n/* c */\nvoid f\n(int n) {\n    n++;\n}\n"), 7);
        assert_eq!(start("int x;\nvoid f(int n)\n{\n    n++;\n}\n"), 7);
    }

    /// Names used by the lines: fields after `.`/`->` (spaces around them too) are none.
    #[test]
    fn fields_are_no_names() {
        let t = "void f(struct S s, struct S *p) {\n    s . a = p -> b + c;\n    s.d = p->e;\n}\n";
        let rope = Rope::from_str(t);
        let r = region(&rope, Lang::C, 1, 2).unwrap();
        let n: Vec<String> = myde_core::extract::names(&rope, Lang::C, &r).into_iter().map(|(n, _)| n).collect();
        assert_eq!(n, ["s", "p", "c"]);
    }

    /// A pointer output becomes `(*a)`, but not where the same name is a field after `. ` or
    /// `-> ` with spaces.
    #[test]
    fn pointer_outputs_skip_spaced_fields() {
        use myde_core::extract::{Pass, Var, build};
        let t = "void f(struct S s, struct S *p, int a) {\n    a = s . a + p -> a + a;\n}\n";
        let rope = Rope::from_str(t);
        let r = region(&rope, Lang::C, 1, 1).unwrap();
        let vars = [Var { name: "a".into(), ty: "int".into(), pass: Pass::Pointer }];
        let (changes, _) = build(&rope, Lang::C, &r, &vars, "teil", "    ");
        assert!(changes[0].text.contains("(*a) = s . a + p -> a + (*a);"), "{:?}", changes[0].text);
    }

    /// Labels: only a `goto` from outside to a label inside refuses the lines (from before them
    /// too); a `goto` to another label or a `?:` with the same name does not.
    #[test]
    fn labels_and_their_gotos() {
        let before = "void f(int n) {\n    goto skip;\n    n++;\nskip:\n    n--;\n}\n";
        assert_eq!(reg(before, 3, 4), Err(ExtractError::Label));
        let alone = "void f(int n) {\n    n++;\nskip:\n    n--;\n}\n";
        assert!(reg(alone, 2, 3).is_ok());
        let other = "void f(int n) {\n    if (n) goto end;\nskip:\n    n--;\nend:\n    n++;\n}\n";
        assert!(reg(other, 2, 3).is_ok());
        let ternary = "void f(int n, int a) {\n    n = n ? a : 0;\n    if (n) goto a;\na:\n    n--;\n}\n";
        assert!(reg(ternary, 1, 1).is_ok(), "a in ?: is no label");
        assert_eq!(reg(before, 2, 1), Err(ExtractError::OutsideFunction), "first after last");
    }

    /// Two blocks are two statements: as the body of a braceless `if` they are refused.
    #[test]
    fn two_blocks_are_two_statements() {
        let t = "void f(int x) {\n    if (x)\n        { a(); } { b(); }\n}\n";
        assert_eq!(reg(t, 2, 2), Err(ExtractError::Partial));
    }

    /// An `else` inside braces belongs to an `if` inside them.
    #[test]
    fn an_else_inside_braces_is_skipped() {
        let t = "void f(int a, int b, int n) {\n    while (n)\n        if (a) { if (b) n--; else n++; } else\n            n -= 2;\n}\n";
        assert_eq!(reg(t, 3, 3).map(|r| r.1.map(|p| &t[p..p + 5])), Ok(Some("while")));
    }

    /// `--k` is the name k (no `->`), also as a pointer output; one at column 0 too.
    #[test]
    fn decrements_and_column_zero() {
        use myde_core::extract::{Pass, Var, build, names};
        let t = "void f(int *k, int n) {\n    n = --k;\nk = 1;\n}\n";
        let rope = Rope::from_str(t);
        let vars = [Var { name: "k".into(), ty: "int".into(), pass: Pass::Pointer }];
        let body = |line: usize| {
            let r = region(&rope, Lang::C, line, line).unwrap();
            let n: Vec<String> = names(&rope, Lang::C, &r).into_iter().map(|(n, _)| n).collect();
            (n, build(&rope, Lang::C, &r, &vars, "teil", "    ").0[0].text.clone())
        };
        let (n, f) = body(1);
        assert_eq!(n, ["n", "k"]);
        assert!(f.contains("n = --(*k);"), "{f:?}");
        let (n, f) = body(2);
        assert_eq!(n, ["k"]);
        assert!(f.contains("(*k) = 1;"), "{f:?}");
    }

    /// `continue` needs its loop selected; another block among the lines does not count.
    #[test]
    fn jumps_need_their_own_loop() {
        let c = "void f(int n) {\n    for (;;) {\n        if (n) continue;\n        n--;\n    }\n}\n";
        assert_eq!(reg(c, 2, 2), Err(ExtractError::Jump));
        assert!(reg(c, 1, 4).is_ok());
        let b = "void f(int n) {\n    for (;;) {\n        if (n) { n--; }\n        break;\n    }\n}\n";
        assert_eq!(reg(b, 2, 3), Err(ExtractError::Jump));
    }

    /// The function is the outermost block after `name(…)`: a macro loop inside it is no function;
    /// the closing brace may not be selected.
    #[test]
    fn the_function_is_the_outer_block() {
        let m = "void f(int n) {\n    list_for_each(n) {\n        n--;\n    }\n}\n";
        assert_eq!(reg(m, 2, 2), Ok((14, None)));
        assert_eq!(reg("void f(void) {\n    g();\n}\n", 1, 2), Err(ExtractError::OutsideFunction));
        assert_eq!(reg("void f(void) {\n    g();\n}", 1, 2), Err(ExtractError::OutsideFunction), "no final newline");
    }

    /// The `while` of a `do` is found by its own braces, not by the first block before it.
    #[test]
    fn the_while_of_a_do_after_another_block() {
        let d = "void f(int x) {\n    if (x) { x++; }\n    do {\n        x++;\n    }\n    while (x < 3);\n}\n";
        assert_eq!(reg(d, 5, 5), Err(ExtractError::Partial));
    }

    /// The body of a braceless `if` is one statement, even with braces, `else` or `do … while`
    /// in it.
    #[test]
    fn one_statement_with_inner_blocks() {
        let e = "void f(int x, int y) {\n    if (x)\n        if (y) { a(); } else { b(); }\n    c();\n}\n";
        assert!(reg(e, 2, 2).is_ok());
        assert!(reg("void f(int x) {\n    if (x)\n        do { x--; } while (x);\n}\n", 2, 2).is_ok());
        assert!(reg("void f(int x) {\n    if (x)\n        s = (struct S){ 1 };\n}\n", 2, 2).is_ok());
        assert_eq!(reg("void f(int x) {\n    if (x)\n        a(); b();\n}\n", 2, 2), Err(ExtractError::Partial));
    }
}
